use super::*;

#[test]
fn color_math_and_expression_contracts() {
    use color::Color;
    for (a, b, amount, expected) in [
        ("#1e1e2e", "#cdd6f4", 0.25, "#44465a"),
        ("#1e1e2e", "#cdd6f4", -0.1, "#100f1e"),
        ("#eff1f5", "#4c4f69", 0.15, "#d5d7df"),
        ("#40a02b", "#4c4f69", 0.2, "#459042"),
    ] {
        assert_eq!(
            Color::parse(a)
                .unwrap()
                .mix(Color::parse(b).unwrap(), amount)
                .to_string(),
            expected
        );
    }
    assert_eq!(Color::BLACK.contrast(Color::WHITE), 21.);
    for rgb in [
        [0, 0, 0],
        [255, 255, 255],
        [1, 2, 3],
        [128, 64, 255],
        [64, 160, 43],
    ] {
        let c = Color(rgb);
        assert_eq!(Color::from_lab(c.lab()), c);
    }
    for expr in [
        "",
        "bg/",
        "bg/abc",
        "bg/2.5",
        "magenta/150%",
        "magenta/-10%",
        "magenta/1.%",
        "magenta/.5%",
        "red~yellow",
        "red~yellow~blue/500",
        "bg/40%/250",
        "bg/250/40%/10",
        "contrast(bg/250",
        "on(bg,nan)",
        "readable(fg,bg,inf)",
        "bg)(",
    ] {
        assert!(expression::Expr::parse(expr).is_err(), "{expr}");
    }
    let expr = expression::Expr::parse("on(bg/250)/12.5%").unwrap();
    let r = expr
        .evaluate(
            &mut |_| unreachable!(),
            Color::parse("#1e1e2e").unwrap(),
            Color::parse("#cdd6f4").unwrap(),
        )
        .unwrap();
    assert_eq!(r.alpha, Some(0.125));
    assert!(
        expression::Expr::parse("contrast(red/30%)")
            .unwrap()
            .evaluate(&mut |_| Ok(Color([255, 0, 0])), Color::BLACK, Color::WHITE)
            .is_err()
    );
}
fn repository() -> (model::Repository, Vec<emitters::Target>) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let repo = model::Repository::load(&root).unwrap();
    let targets = emitters::targets(&repo).unwrap();
    (repo, targets)
}
const PROFILE: &str = "# hosts\n{\n  theme = mocha  # base\n  shared/obsidian = latte\n  linux/kde = latte\n}\n\narchie {\n  hostname = archie\n\n  hardware {\n    cpu = Test\n  }\n}\n";

#[test]
fn themes_resolve_from_package_to_group_to_the_unnamed_block() {
    let (repo, targets) = repository();
    let selected = selection::Selection::parse(&repo, &targets, PROFILE).unwrap();
    assert_eq!(selected.default(), "mocha");
    for (path, profile, scope) in [
        ("shared/obsidian/theme.css", "latte", "shared/obsidian"),
        ("shared/zsh/20-theme.zsh", "mocha", "shared"),
        ("linux/kde/plasma/kdeglobals", "latte", "linux/kde"),
        ("linux/arch/fastfetch/config.jsonc", "mocha", "linux/arch"),
    ] {
        assert_eq!(selected.for_path(path), profile, "{path}");
        assert_eq!(selected.scope_of(path), scope, "{path}");
    }
}

#[test]
fn switching_a_theme_edits_only_the_unnamed_block() {
    use selection::Scope;
    let (repo, targets) = repository();
    let selected = selection::Selection::parse(&repo, &targets, PROFILE).unwrap();
    let hosts = &PROFILE[PROFILE.find("}\n\narchie").unwrap()..];
    let switched =
        |scope: &Scope, profile: &str| selection::switched(PROFILE, &selected, scope, profile);
    assert_eq!(
        switched(&Scope::Global, "latte"),
        format!("# hosts\n{{\n  theme = latte  # base\n{hosts}")
    );
    assert_eq!(switched(&Scope::Default, "mocha"), PROFILE);
    assert_eq!(
        switched(&Scope::Named("shared/zsh".into()), "latte"),
        PROFILE.replace(
            "linux/kde = latte\n",
            "linux/kde = latte\n  shared/zsh = latte\n"
        )
    );
    assert_eq!(
        switched(&Scope::Named("linux/kde".into()), "mocha"),
        PROFILE.replace("linux/kde = latte", "linux/kde = mocha")
    );
}

#[test]
fn unusable_theme_assignments_are_reported_with_their_lines() {
    let (repo, targets) = repository();
    for (source, expected) in [
        ("archie {\n}\n", "the unnamed block must set 'theme'"),
        ("{\n  theme = nope\n}\n", "line 2: unknown profile 'nope'"),
        ("{\n  theme =\n}\n", "line 2: 'theme' has no profile"),
        (
            "{\n  theme = mocha\n  linux/nope = latte\n}\n",
            "line 3: nothing generated is scoped to 'linux/nope'",
        ),
        (
            "{\n  theme = mocha\n  shared = latte\n}\n",
            "line 3: 'shared' is set by 'theme'",
        ),
        (
            "{\n  theme = mocha\n}\n\narchie {\n  theme = latte\n}\n",
            "line 6: 'archie' cannot set a theme",
        ),
        (
            "{\n  theme = mocha\n}\n\n{\n  theme = latte\n}\n",
            "line 5: only one unnamed block is allowed",
        ),
    ] {
        let error = selection::Selection::parse(&repo, &targets, source).unwrap_err();
        assert!(error.starts_with("config/profile.dotfile is not usable:"));
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

#[test]
fn marker_ini_and_lua_edits_preserve_surroundings_and_escaping() {
    assert_eq!(
        render::between(
            "before\n  # theme:x\n  old\n  # theme:x:end\nafter",
            "x",
            &["new".into(), "".into(), "last".into()]
        )
        .unwrap(),
        "before\n  # theme:x\n  new\n\n  last\n  # theme:x:end\nafter"
    );
    assert!(render::between("no markers", "x", &[]).is_err());
    assert!(render::between("# theme:x:end\n# theme:x", "x", &[]).is_err());
    assert_eq!(
        render::section("[A]\nold=1\n\n\n[B]\ny=2\n", "A", &["new=2".into()]).unwrap(),
        "[A]\nnew=2\n\n\n[B]\ny=2\n"
    );
    assert_eq!(
        render::ini("[A]\na=1\nz=2\n", "A", "m", "3").unwrap(),
        "[A]\na=1\nm=3\nz=2\n"
    );
    assert!(render::ini("[A]\na=1\n", "B", "x", "3").is_err());
    assert_eq!(render::lua_key("regular_key"), "regular_key");
    assert_eq!(render::lua_key("end"), "[\"end\"]");
    assert_eq!(render::lua_key("a-b"), "[\"a-b\"]");
    assert_eq!(render::lua("a\"b\\c"), "\"a\\\"b\\\\c\"");
}
