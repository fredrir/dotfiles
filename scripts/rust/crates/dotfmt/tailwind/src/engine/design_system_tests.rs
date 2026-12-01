use biome_rowan::{Direction, NodeCache};
use biome_tailwind_parser::parse_tailwind_with_options;
use biome_tailwind_syntax::TailwindSyntaxKind;

use crate::project::{CustomVariant, ThemeModel, ThemeVariable, UtilityDefinition};

use super::*;

fn variable(name: &str, value: &str) -> ThemeVariable {
    ThemeVariable {
        name: name.into(),
        value: value.into(),
        options: Vec::new(),
    }
}

fn theme_with(variables: Vec<ThemeVariable>) -> ThemeModel {
    ThemeModel {
        version: Some(4),
        theme: variables,
        ..ThemeModel::default()
    }
}

fn utility(name: &str, body: &str) -> UtilityDefinition {
    UtilityDefinition {
        name: name.into(),
        declarations: Vec::new(),
        body: body.into(),
    }
}

#[test]
fn default_design_system_is_the_built_in_v4_configuration() {
    let design = TailwindDesignSystem::default();

    assert!(design.is_default());
    assert!(design.has_theme_key(ThemeNamespace::Color, "red-500"));
    assert!(design.has_theme_key(ThemeNamespace::Radius, "lg"));
    // Spacing is multiplier-based rather than a fixed key set.
    assert!(!design.has_theme_key(ThemeNamespace::Spacing, "4"));
    assert!(matches!(
        design.theme_lookup(ThemeNamespace::Breakpoint, "sm"),
        ThemeLookup::Default
    ));
    assert_eq!(design.prefix(), None);
    assert!(!design.important());
}

#[test]
fn custom_colors_spacing_fonts_breakpoints_and_line_heights_are_known() {
    let design = TailwindDesignSystem::from_theme(&theme_with(vec![
        variable("--color-brand", "#00f"),
        variable("--spacing-18", "4.5rem"),
        variable("--font-display", "Inter, sans-serif"),
        variable("--breakpoint-3xl", "120rem"),
        variable("--text-huge", "5rem"),
        variable("--text-huge--line-height", "1.1"),
        variable("--percentage-half", "0.5"),
    ]))
    .unwrap();

    assert_eq!(design.stylesheet_color("brand"), Some("#00f"));
    assert!(design.has_theme_key(ThemeNamespace::Color, "brand"));
    assert!(design.has_theme_key(ThemeNamespace::Spacing, "18"));
    assert!(design.has_theme_key(ThemeNamespace::Font, "display"));
    assert!(matches!(
        design.theme_lookup(ThemeNamespace::Breakpoint, "3xl"),
        ThemeLookup::Defined("120rem")
    ));
    assert!(design.has_theme_value("--color", "brand"));
    assert!(design.has_theme_value("--percentage", "half"));
    assert!(design.theme_pairs(ThemeNamespace::Text, "huge", "line-height"));
    // Built-in font sizes keep their generated line-height pairing.
    assert!(design.theme_pairs(ThemeNamespace::Text, "lg", "line-height"));
}

#[test]
fn namespace_reset_and_individual_initial_removal_work_together() {
    let design = TailwindDesignSystem::from_theme(&theme_with(vec![
        variable("--color-*", "initial"),
        variable("--color-brand", "#00f"),
        variable("--color-red-600", "initial"),
    ]))
    .unwrap();

    assert!(design.has_theme_key(ThemeNamespace::Color, "brand"));
    assert!(!design.has_theme_key(ThemeNamespace::Color, "red-500"));
    assert!(!design.has_theme_key(ThemeNamespace::Color, "red-600"));
    // Other namespaces keep their built-in values.
    assert!(design.has_theme_key(ThemeNamespace::Radius, "lg"));
    assert_eq!(design.stylesheet_color("red-600"), None);
}

#[test]
fn individual_initial_only_removes_one_key_until_it_is_defined_again() {
    let mut design = TailwindDesignSystem::default();
    design.add_theme_variable("--color-red-500", " initial ");

    assert!(!design.has_theme_key(ThemeNamespace::Color, "red-500"));
    assert!(design.has_theme_key(ThemeNamespace::Color, "red-600"));

    design.add_theme_variable("--color-red-500", "#f00");
    assert!(design.has_theme_key(ThemeNamespace::Color, "red-500"));
}

#[test]
fn reset_all_namespaces_removes_defaults_and_earlier_values() {
    let design = TailwindDesignSystem::from_theme(&theme_with(vec![
        variable("--color-brand", "#00f"),
        variable("--*", "initial"),
        variable("--radius-card", "0.75rem"),
    ]))
    .unwrap();

    assert!(!design.has_theme_key(ThemeNamespace::Color, "brand"));
    assert!(!design.has_theme_key(ThemeNamespace::Color, "red-500"));
    assert!(!design.has_theme_key(ThemeNamespace::Radius, "lg"));
    assert!(design.has_theme_key(ThemeNamespace::Radius, "card"));
}

#[test]
fn namespace_reset_keeps_sibling_namespaces_and_removes_sub_properties() {
    let design = TailwindDesignSystem::from_theme(&theme_with(vec![
        variable("--text-shadow-glow", "0 0 1rem #0ff"),
        variable("--text-huge", "5rem"),
        variable("--text-huge--line-height", "1.1"),
        variable("--font-weight-black", "950"),
        variable("--font-display", "Inter"),
        variable("--text-*", "initial"),
        variable("--font-*", "initial"),
    ]))
    .unwrap();

    assert!(design.has_theme_key(ThemeNamespace::TextShadow, "glow"));
    assert!(!design.has_theme_key(ThemeNamespace::Text, "huge"));
    assert!(!design.theme_pairs(ThemeNamespace::Text, "huge", "line-height"));
    assert!(design.has_theme_key(ThemeNamespace::FontWeight, "black"));
    assert!(!design.has_theme_key(ThemeNamespace::Font, "display"));
}

#[test]
fn values_outside_known_namespaces_follow_resets() {
    let design = TailwindDesignSystem::from_theme(&theme_with(vec![
        variable("--percentage-half", "0.5"),
        variable("--percentages-half", "0.5"),
        variable("--percentage-*", "initial"),
        variable("--percentage-full", "1"),
    ]))
    .unwrap();

    assert!(!design.has_theme_value("--percentage", "half"));
    assert!(design.has_theme_value("--percentages", "half"));
    assert!(design.has_theme_value("--percentage", "full"));
    // Known namespaces keep their default keys.
    assert!(design.has_theme_value("--color", "red-500"));
}

#[test]
fn default_theme_values_do_not_override_regular_values() {
    let design = TailwindDesignSystem::from_theme(&theme_with(vec![
        ThemeVariable {
            name: "--color-brand".into(),
            value: "#111".into(),
            options: Vec::new(),
        },
        ThemeVariable {
            name: "--color-brand".into(),
            value: "#222".into(),
            options: vec!["default".into()],
        },
        ThemeVariable {
            name: "--color-brand".into(),
            value: "#333".into(),
            options: Vec::new(),
        },
        ThemeVariable {
            name: "--color-brand".into(),
            value: "#444".into(),
            options: vec!["default".into()],
        },
    ]))
    .unwrap();

    assert_eq!(design.stylesheet_color("brand"), Some("#333"));

    let defaults = TailwindDesignSystem::from_theme(&theme_with(vec![
        ThemeVariable {
            name: "--color-brand".into(),
            value: "#111".into(),
            options: vec!["default".into()],
        },
        ThemeVariable {
            name: "--color-brand".into(),
            value: "#222".into(),
            options: vec!["default".into()],
        },
    ]))
    .unwrap();
    assert_eq!(defaults.stylesheet_color("brand"), Some("#222"));
}

#[test]
fn static_utility_gets_a_property_signature_and_declared_properties() {
    let design = TailwindDesignSystem::from_theme(&ThemeModel {
        version: Some(4),
        utilities: vec![utility(
            "btn-primary",
            "color: red; background-color: blue;",
        )],
        ..ThemeModel::default()
    })
    .unwrap();

    let custom = design.utility("btn-primary").expect("custom utility");
    let mut expected = vec![PROPERTY_INDEX["color"], PROPERTY_INDEX["background-color"]];
    expected.sort_unstable();
    assert_eq!(custom.signature.as_ref(), expected.as_slice());
    assert_eq!(custom.count, 2);
    let properties: Vec<&str> = custom
        .properties
        .as_ref()
        .expect("plain declarations")
        .iter()
        .map(AsRef::as_ref)
        .collect();
    assert_eq!(properties, ["background-color", "color"]);
}

#[test]
fn nested_utility_declarations_count_but_have_no_declared_property_set() {
    let design = TailwindDesignSystem::from_theme(&ThemeModel {
        version: Some(4),
        utilities: vec![utility(
            "card",
            "display: block; & > span { color: red; } @media (width >= 40rem) { margin: 1rem; }",
        )],
        ..ThemeModel::default()
    })
    .unwrap();

    let custom = design.utility("card").expect("custom utility");
    assert_eq!(custom.count, 3);
    assert_eq!(custom.signature.len(), 3);
    assert!(custom.properties.is_none());
}

#[test]
fn duplicate_static_definitions_compile_together_and_lose_their_property_set() {
    let design = TailwindDesignSystem::from_theme(&ThemeModel {
        version: Some(4),
        utilities: vec![
            utility("btn", "color: red;"),
            utility("btn", "background-color: blue;"),
        ],
        ..ThemeModel::default()
    })
    .unwrap();

    let custom = design.utility("btn").expect("custom utility");
    assert_eq!(custom.count, 1);
    assert_eq!(
        custom.signature.as_ref(),
        &[PROPERTY_INDEX["background-color"]]
    );
    assert!(custom.properties.is_none());
}

#[test]
fn functional_utility_parses_value_and_modifier_arguments_in_order() {
    let design = TailwindDesignSystem::from_theme(&ThemeModel {
        version: Some(4),
        utilities: vec![utility(
            "tab-*",
            r#"
            tab-size: --value(integer);
            tab-size: --value(--tab-size);
            tab-size: --value([integer]);
            tab-size: --value([*]);
            tab-size: --value("auto");
            opacity: --modifier(integer);
            border-width: --spacing(--value(number));
            "#,
        )],
        ..ThemeModel::default()
    })
    .unwrap();

    assert!(design.has_functional_utilities());
    assert!(design.is_functional_root("tab"));
    let definitions = design.functional_utility("tab");
    assert_eq!(definitions.len(), 1);
    let custom = &definitions[0];
    assert!(custom.has_only_declarations);
    assert_eq!(custom.declarations.len(), 7);
    assert_eq!(custom.declarations[0].name.as_ref(), "tab-size");
    assert_eq!(
        custom.declarations[0].property,
        PROPERTY_INDEX.get("tab-size").copied()
    );
    assert!(matches!(
        custom.declarations[0].functions[0].arguments.as_ref(),
        [ValueArgument::Bare(BareValueType::Integer)]
    ));
    assert!(matches!(
        custom.declarations[1].functions[0].arguments.as_ref(),
        [ValueArgument::Theme(reference)] if reference.as_ref() == "--tab-size"
    ));
    assert!(matches!(
        custom.declarations[2].functions[0].arguments.as_ref(),
        [ValueArgument::Arbitrary(Some(CssDataType::Integer))]
    ));
    assert!(matches!(
        custom.declarations[3].functions[0].arguments.as_ref(),
        [ValueArgument::AnyArbitrary]
    ));
    assert!(matches!(
        custom.declarations[4].functions[0].arguments.as_ref(),
        [ValueArgument::Literal(literal)] if literal.as_ref() == "auto"
    ));
    assert!(custom.declarations[5].functions[0].is_modifier);
    assert!(matches!(
        custom.declarations[5].functions[0].arguments.as_ref(),
        [ValueArgument::Bare(BareValueType::Integer)]
    ));
    // A wrapper such as `--spacing(…)` is transparent to the native engine.
    assert_eq!(custom.declarations[6].functions.len(), 1);
    assert!(matches!(
        custom.declarations[6].functions[0].arguments.as_ref(),
        [ValueArgument::Bare(BareValueType::Number)]
    ));
}

#[test]
fn functional_utility_with_apply_or_nested_rules_is_not_plain() {
    let design = TailwindDesignSystem::from_theme(&ThemeModel {
        version: Some(4),
        utilities: vec![
            utility(
                "slide-*",
                "translate: --value(integer); @apply transition-transform;",
            ),
            utility(
                "fade-*",
                "opacity: --value(integer); &:hover { opacity: 0.5; }",
            ),
        ],
        ..ThemeModel::default()
    })
    .unwrap();

    assert!(!design.functional_utility("slide")[0].has_only_declarations);
    assert!(!design.functional_utility("fade")[0].has_only_declarations);
    assert_eq!(design.functional_utility("fade")[0].declarations.len(), 2);
}

#[test]
fn negative_functional_utility_roots_join_the_parser_base_names() {
    let design = TailwindDesignSystem::from_theme(&ThemeModel {
        version: Some(4),
        utilities: vec![utility("-zoom-in-*", "scale: --value(integer);")],
        ..ThemeModel::default()
    })
    .unwrap();

    assert!(design.is_functional_root("zoom-in"));
    assert_eq!(design.functional_utility("-zoom-in").len(), 1);

    let parsed = parse_tailwind_with_options(
        "-zoom-in-50",
        &mut NodeCache::default(),
        design.parser_options(),
    );
    assert!(!parsed.has_errors());
    let base = parsed
        .syntax()
        .descendants_tokens(Direction::Next)
        .find(|token| token.kind() == TailwindSyntaxKind::TW_BASE)
        .map(|token| token.text_trimmed().to_string());
    assert_eq!(base.as_deref(), Some("zoom-in"));
}

#[test]
fn custom_variants_keep_declaration_order_and_first_definition() {
    let design = TailwindDesignSystem::from_theme(&ThemeModel {
        version: Some(4),
        variants: vec![
            CustomVariant {
                name: "theme-midnight".into(),
                selector: Some("&:where(.midnight *)".into()),
                body: None,
            },
            CustomVariant {
                name: "pointer-fine".into(),
                selector: None,
                body: Some("&:hover".into()),
            },
            CustomVariant {
                name: "theme-midnight".into(),
                selector: Some("&".into()),
                body: None,
            },
        ],
        ..ThemeModel::default()
    })
    .unwrap();

    assert_eq!(design.variant("theme-midnight"), Some(0));
    assert_eq!(design.variant("pointer-fine"), Some(1));
    assert_eq!(design.variant("missing"), None);
}

#[test]
fn prefix_and_important_come_from_the_model_and_theme_options() {
    let mut model = theme_with(vec![variable("--color-brand", "#00f")]);
    model.prefix = Some("tw".into());
    model.important = true;
    let design = TailwindDesignSystem::from_theme(&model).unwrap();
    assert_eq!(design.prefix(), Some("tw"));
    assert!(design.important());

    let from_options = TailwindDesignSystem::from_theme(&theme_with(vec![ThemeVariable {
        name: "--radius-card".into(),
        value: "0.75rem".into(),
        options: vec!["inline".into(), "prefix(xl)".into(), "important".into()],
    }]))
    .unwrap();
    assert_eq!(from_options.prefix(), Some("xl"));
    assert!(from_options.important());

    let mut overridden = from_options;
    overridden.set_prefix(Some("app".into()));
    overridden.set_important(false);
    assert_eq!(overridden.prefix(), Some("app"));
    assert!(!overridden.important());
}

#[test]
fn declared_properties_rejects_empty_and_duplicate_sets() {
    assert!(declared_properties([]).is_none());
    assert!(declared_properties(["color", "color"]).is_none());
    let names = declared_properties(["width", "display"]).unwrap();
    assert_eq!(
        names.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
        ["display", "width"]
    );
}
