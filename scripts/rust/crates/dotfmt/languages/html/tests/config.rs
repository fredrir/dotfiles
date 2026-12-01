#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use dotfmt_core::config::{Setting, Settings};
use dotfmt_core::diagnostic::DiagnosticKind;
use dotfmt_html::config::{Config, IndentType, LineEndings};
use dotfmt_tailwind::config::{Consumers, SETTING_KEYS};
use markup_fmt::config::{ClosingTagLineBreakForEmpty, Quotes};

fn settings(entries: &[(&str, &str)]) -> Settings {
    entries
        .iter()
        .map(|(key, value)| {
            (
                (*key).to_owned(),
                Setting {
                    value: (*value).to_owned(),
                    source: PathBuf::from("project/dotfmt.dotfile"),
                    line: 7,
                    global: false,
                },
            )
        })
        .collect()
}

#[test]
fn defaults_match_the_documented_markup_options() {
    let config = Config::default();
    assert_eq!(config.indent, 2);
    assert_eq!(config.indent_type, IndentType::Spaces);
    assert_eq!(config.width, 80);
    assert!(config.final_newline);
    assert_eq!(config.line_endings, LineEndings::Unix);
    assert!(matches!(config.quotes, Quotes::Double));
    assert!(!config.format_comments);
    assert!(!config.closing_bracket_same_line);
    assert!(matches!(
        config.closing_tag_line_break_for_empty,
        ClosingTagLineBreakForEmpty::Fit
    ));
    assert_eq!(config.max_attrs_per_line, None);
    assert!(!config.prefer_attrs_single_line);
    assert!(config.single_attr_same_line);
    assert!(config.script_indent);
    assert!(config.style_indent);
    assert_eq!(config.tailwind.attributes, ["class", "className"]);
    assert_eq!(config.tailwind.version, dotfmt_tailwind::Version::Auto);
    assert!(!config.tailwind.collapse);
    assert!(!config.tailwind.collapse_logical);
    assert!(config.tailwind_enabled());
}

#[test]
fn markup_options_forward_every_html_specific_option() {
    let config = Config {
        indent: 4,
        indent_type: IndentType::Tabs,
        width: 100,
        quotes: Quotes::Single,
        format_comments: true,
        closing_bracket_same_line: true,
        closing_tag_line_break_for_empty: ClosingTagLineBreakForEmpty::Never,
        max_attrs_per_line: Some(3),
        prefer_attrs_single_line: true,
        single_attr_same_line: false,
        script_indent: false,
        style_indent: false,
        ..Config::default()
    };
    let options = config.markup_options();
    assert_eq!(options.layout.print_width, 100);
    assert!(options.layout.use_tabs);
    assert_eq!(options.layout.indent_width, 4);
    assert!(matches!(options.language.quotes, Quotes::Single));
    assert!(options.language.format_comments);
    assert!(options.language.closing_bracket_same_line);
    assert!(matches!(
        options.language.closing_tag_line_break_for_empty,
        ClosingTagLineBreakForEmpty::Never
    ));
    assert_eq!(
        options.language.max_attrs_per_line.map(|value| value.get()),
        Some(3)
    );
    assert!(options.language.prefer_attrs_single_line);
    assert!(!options.language.single_attr_same_line);
    assert!(!options.language.script_indent);
    assert!(!options.language.style_indent);
    assert_eq!(options.language.ignore_comment_directive, "prettier-ignore");
    assert_eq!(
        options.language.ignore_file_comment_directive,
        "prettier-ignore-file"
    );
}

fn global(key: &str, value: &str) -> Config {
    Config::from_settings(
        &[(
            key.to_owned(),
            Setting {
                value: value.to_owned(),
                source: PathBuf::from("project/dotfmt.dotfile"),
                line: 7,
                global: true,
            },
        )]
        .into(),
    )
    .unwrap()
}

#[test]
fn global_width_and_indent_clamp_but_local_settings_stay_strict() {
    for width in [321, 400, 10_000] {
        assert_eq!(global("width", &width.to_string()).width, 320, "{width}");
    }
    for indent in 17..=24 {
        assert_eq!(
            global("indent", &indent.to_string()).indent,
            indent,
            "{indent}"
        );
    }
    assert_eq!(global("indent", "25").indent, 24);
    for (key, value) in [("width", "321"), ("indent", "25")] {
        assert!(
            Config::from_settings(&settings(&[(key, value)])).is_err(),
            "{key}={value}"
        );
    }
}

#[test]
fn indent_zero_is_a_configuration_error() {
    let error = Config::from_settings(&settings(&[("indent", "0")])).unwrap_err();
    assert_eq!(error.kind, DiagnosticKind::Configuration);
    assert_eq!(error.message, "indent must be between 1 and 24, not 0");
    let error = Config::from_settings(&settings(&[("indent", "-1")])).unwrap_err();
    assert_eq!(error.message, "indent must be a number, not -1");
}

#[test]
fn indent_one_still_formats() {
    let config = Config::from_settings(&settings(&[("indent", "1")])).unwrap();
    let output = dotfmt_html::format(
        Path::new("x.html"),
        "<div>\n<span>x</span>\n</div>",
        &config,
        dotfmt_html::dialect::Dialect::Auto,
    )
    .unwrap();
    assert_eq!(output, "<div>\n <span>x</span>\n</div>\n");
}

#[test]
fn component_html_paths_resolve_to_the_angular_dialect() {
    use dotfmt_html::dialect::Dialect;

    for path in [
        "app.component.html",
        "APP.COMPONENT.HTML",
        "src/app/users/user-list.component.html",
    ] {
        assert_eq!(
            Dialect::for_path(Path::new(path)),
            Some(Dialect::Angular),
            "{path}"
        );
        assert_eq!(
            Dialect::Auto.resolve(Dialect::Auto, Path::new(path)),
            Dialect::Angular,
            "{path}"
        );
    }
    for path in [
        "index.html",
        "app.component.htm",
        "mycomponent.html",
        "component.html",
    ] {
        assert_eq!(
            Dialect::for_path(Path::new(path)),
            Some(Dialect::Html),
            "{path}"
        );
        assert_eq!(
            Dialect::Auto.resolve(Dialect::Auto, Path::new(path)),
            Dialect::Html,
            "{path}"
        );
    }
}

#[test]
fn explicit_dialect_settings_override_component_html_detection() {
    use dotfmt_html::dialect::Dialect;

    let component = Path::new("app.component.html");
    assert_eq!(
        Dialect::Auto.resolve(Dialect::Html, component),
        Dialect::Html
    );
    assert_eq!(
        Dialect::Auto.resolve(Dialect::Angular, Path::new("index.html")),
        Dialect::Angular
    );
}

#[test]
fn settings_cover_layout_options_and_tailwind_attributes() {
    let config = Config::from_settings(&settings(&[
        ("indent", "4"),
        ("indent_type", "tabs"),
        ("width", "100"),
        ("final_newline", "false"),
        ("line_endings", "windows"),
        ("quotes", "single"),
        ("format_comments", "true"),
        ("closing_bracket_same_line", "true"),
        ("closing_tag_line_break_for_empty", "always"),
        ("max_attrs_per_line", "2"),
        ("prefer_attrs_single_line", "true"),
        ("single_attr_same_line", "false"),
        ("script_indent", "false"),
        ("style_indent", "false"),
        ("tailwind", "on"),
        ("tailwind_order", "rust"),
        ("tailwind_attributes", "class, className, tw"),
        ("tailwind_dedupe", "true"),
        ("tailwind_merge", "true"),
        ("dialect", "vue"),
    ]))
    .unwrap();
    assert_eq!(config.indent, 4);
    assert_eq!(config.indent_type, IndentType::Tabs);
    assert_eq!(config.width, 100);
    assert!(!config.final_newline);
    assert_eq!(config.line_endings, LineEndings::Windows);
    assert!(matches!(config.quotes, Quotes::Single));
    assert!(config.format_comments);
    assert!(config.closing_bracket_same_line);
    assert!(matches!(
        config.closing_tag_line_break_for_empty,
        ClosingTagLineBreakForEmpty::Always
    ));
    assert_eq!(config.max_attrs_per_line, Some(2));
    assert!(config.prefer_attrs_single_line);
    assert!(!config.single_attr_same_line);
    assert!(!config.script_indent);
    assert!(!config.style_indent);
    assert!(config.tailwind_enabled());
    assert_eq!(config.tailwind.order, dotfmt_tailwind::OrderSource::Rust);
    assert_eq!(config.tailwind.attributes, ["class", "className", "tw"]);
    assert!(config.tailwind.dedupe);
    assert!(config.tailwind.merge);
    assert_eq!(config.dialect, dotfmt_html::dialect::Dialect::Vue);
}

#[test]
fn tailwind_version_collapse_and_patterns_are_parsed() {
    let config = Config::from_settings(&settings(&[
        ("tailwind_version", "4"),
        ("tailwind_collapse", "true"),
        ("tailwind_collapse_logical", "true"),
        ("tailwind_attributes", "class, /^ng[A-Z]\\w*$/i"),
    ]))
    .unwrap();
    assert_eq!(config.tailwind.version, dotfmt_tailwind::Version::V4);
    assert!(config.tailwind.collapse);
    assert!(config.tailwind.collapse_logical);
    assert_eq!(config.tailwind.attributes, ["class", "/^ng[A-Z]\\w*$/i"]);
}

#[test]
fn tailwind_pattern_settings_are_validated_at_config_time() {
    let config =
        Config::from_settings(&settings(&[("tailwind_attributes", "class, /^data-tw-/")])).unwrap();
    assert_eq!(config.tailwind.attributes, ["class", "/^data-tw-/"]);

    // A pattern that does not compile is a configuration diagnostic, never a
    // literal name and never a per-file formatting failure.
    for (key, value) in [
        ("tailwind_attributes", "class, /(/"),
        ("tailwind_attributes", "/x/q"),
    ] {
        let error = Config::from_settings(&settings(&[(key, value)])).unwrap_err();
        assert_eq!(error.kind, DiagnosticKind::Configuration);
        assert!(
            error.message.starts_with(key),
            "{key}={value:?} must name the setting: {error}"
        );
        assert!(
            error.message.contains("invalid pattern"),
            "{key}={value:?}: {error}"
        );
        assert_eq!(error.line, Some(7));
        assert_eq!(
            error.path.as_deref(),
            Some(Path::new("project/dotfmt.dotfile"))
        );
    }

    // An empty list clears the setting and stays valid.
    let config = Config::from_settings(&settings(&[("tailwind_attributes", "")])).unwrap();
    assert!(config.tailwind.attributes.is_empty());
}

#[test]
fn tailwind_consumers_match_what_html_reads() {
    // HTML reads attribute patterns only; function patterns belong to the
    // TypeScript/JavaScript formatters.
    let error = Config::from_settings(&settings(&[("tailwind_functions", "cn")])).unwrap_err();
    assert_eq!(error.kind, DiagnosticKind::Configuration);
    assert_eq!(error.message, "unknown setting: tailwind_functions");

    let config = Config::from_settings(&settings(&[("tailwind_attributes", "class, tw")])).unwrap();
    assert_eq!(config.tailwind.attributes, ["class", "tw"]);

    let suffixes: Vec<&str> = SETTING_KEYS
        .iter()
        .filter(|(_, consumers)| consumers.intersects(Consumers::HTML))
        .map(|(suffix, _)| *suffix)
        .collect();
    assert_eq!(
        suffixes,
        [
            "",
            "order",
            "version",
            "dedupe",
            "merge",
            "canonicalize",
            "collapse",
            "collapse_logical",
            "apply",
            "preserve_whitespace",
            "preserve_duplicates",
            "attributes",
        ]
    );
    for (key, value) in [
        ("tailwind", "auto"),
        ("tailwind_order", "auto"),
        ("tailwind_version", "auto"),
        ("tailwind_dedupe", "true"),
        ("tailwind_merge", "true"),
        ("tailwind_canonicalize", "true"),
        ("tailwind_collapse", "true"),
        ("tailwind_collapse_logical", "true"),
        ("tailwind_apply", "false"),
        ("tailwind_preserve_whitespace", "true"),
        ("tailwind_preserve_duplicates", "true"),
    ] {
        Config::from_settings(&settings(&[(key, value)]))
            .unwrap_or_else(|error| panic!("{key}={value}: {error}"));
    }
}

#[test]
fn quote_style_auto_variants_map_to_double_or_single() {
    for (value, expected) in [
        ("auto", Quotes::Double),
        ("auto-prefer-double", Quotes::Double),
        ("auto-prefer-single", Quotes::Single),
    ] {
        for key in ["quotes", "quote_style"] {
            let config = Config::from_settings(&settings(&[(key, value)])).unwrap();
            assert_eq!(
                std::mem::discriminant(&config.quotes),
                std::mem::discriminant(&expected),
                "{key}={value}"
            );
        }
    }
}

#[test]
fn invalid_option_values_name_the_setting() {
    for (key, value, expected) in [
        ("indent_type", "wide", "indent_type must be spaces or tabs"),
        ("width", "0", "width must be between 1 and 320"),
        (
            "closing_tag_line_break_for_empty",
            "sometimes",
            "closing_tag_line_break_for_empty must be always, fit or never",
        ),
        (
            "script_indent",
            "sometimes",
            "script_indent must be true or false",
        ),
        ("tailwind", "maybe", "tailwind must be off, on or auto"),
        (
            "tailwind_order",
            "alphabetical",
            "tailwind_order must be auto, project or rust",
        ),
        (
            "tailwind_version",
            "5",
            "tailwind_version must be auto, 3 or 4",
        ),
        ("dialect", "razor", "unknown html dialect"),
    ] {
        let error = Config::from_settings(&settings(&[(key, value)])).unwrap_err();
        assert_eq!(error.kind, DiagnosticKind::Configuration);
        assert!(error.message.contains(expected), "{key}: {error}");
        assert_eq!(error.line, Some(7));
    }
}

#[test]
fn unknown_keys_are_rejected_with_the_setting_source() {
    let error = Config::from_settings(&settings(&[("unknown_key", "1")])).unwrap_err();
    assert_eq!(error.kind, DiagnosticKind::Configuration);
    assert_eq!(
        error.path.as_deref(),
        Some(std::path::Path::new("project/dotfmt.dotfile"))
    );
    assert_eq!(error.line, Some(7));
    assert_eq!(error.message, "unknown setting: unknown_key");
}

#[test]
fn tailwind_paths_keep_the_declaring_config_layer() {
    let config = Config::from_settings(&settings(&[
        ("tailwind_stylesheet", "styles/app.css"),
        ("tailwind_config", "tailwind.config.ts"),
    ]))
    .unwrap();
    assert_eq!(
        config.tailwind.stylesheet.as_deref(),
        Some(std::path::Path::new("styles/app.css"))
    );
    assert_eq!(
        config.tailwind.stylesheet_base.as_deref(),
        Some(std::path::Path::new("project"))
    );
    assert_eq!(
        config.tailwind.config_base.as_deref(),
        Some(std::path::Path::new("project"))
    );
}

#[test]
fn tailwind_can_be_disabled_and_none_clears_the_attribute_limit() {
    let config = Config::from_settings(&settings(&[
        ("tailwind", "off"),
        ("tailwind_attributes", ""),
        ("max_attrs_per_line", "none"),
    ]))
    .unwrap();
    assert!(!config.tailwind_enabled());
    assert!(config.tailwind.attributes.is_empty());
    assert_eq!(config.max_attrs_per_line, None);
}
