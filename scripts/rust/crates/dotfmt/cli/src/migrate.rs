use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Map, Value};

use crate::args::Cli;
use dotfmt_tailwind::Config;

pub fn run(cli: &Cli, source: &str) -> Result<ExitCode, String> {
    if source != "prettier" {
        return Err(format!("unsupported migration source: {source}"));
    }
    let root = cli
        .targets
        .first()
        .map_or_else(|| PathBuf::from("."), PathBuf::clone);
    let root = if root.is_file() {
        root.parent().unwrap_or(Path::new(".")).to_path_buf()
    } else {
        root
    };
    let mut config = Map::new();
    let mut warnings = Vec::new();
    read_package_json(&root, &mut config, &mut warnings)?;
    read_rc(&root, &mut config, &mut warnings)?;
    let output = render(&config, &mut warnings);
    print!("{output}");
    for warning in warnings {
        eprintln!("dotfmt: migrate: {warning}");
    }
    Ok(ExitCode::SUCCESS)
}

fn read_package_json(
    root: &Path,
    config: &mut Map<String, Value>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let path = root.join("package.json");
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(());
    };
    let package: Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    if let Some(prettier) = package.get("prettier") {
        merge_prettier(prettier, config, warnings);
    }
    Ok(())
}

fn read_rc(
    root: &Path,
    config: &mut Map<String, Value>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    for name in [".prettierrc", ".prettierrc.json"] {
        let path = root.join(name);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(value) => merge_prettier(&value, config, warnings),
            Err(error) => warnings.push(format!("{}: ignored: {error}", path.display())),
        }
    }
    for name in [
        ".prettierrc.js",
        ".prettierrc.cjs",
        ".prettierrc.mjs",
        ".prettierrc.ts",
        "prettier.config.js",
        "prettier.config.cjs",
        "prettier.config.mjs",
        "prettier.config.ts",
    ] {
        if root.join(name).is_file() {
            warnings.push(format!(
                "{name} is JavaScript; export a JSON config or copy its values manually"
            ));
        }
    }
    Ok(())
}

fn merge_prettier(value: &Value, config: &mut Map<String, Value>, warnings: &mut Vec<String>) {
    let Some(object) = value.as_object() else {
        warnings.push("prettier config is not an object".to_owned());
        return;
    };
    for (key, value) in object {
        if key == "overrides" {
            warnings.push(
                "Prettier overrides are not migrated; use language blocks or included_files"
                    .to_owned(),
            );
            continue;
        }
        config.insert(key.clone(), value.clone());
    }
}

fn render(config: &Map<String, Value>, warnings: &mut Vec<String>) -> String {
    let width = number(config, "printWidth").unwrap_or(80);
    let indent = number(config, "tabWidth").unwrap_or(2);
    let tabs = boolean(config, "useTabs").unwrap_or(false);
    let single = boolean(config, "singleQuote").unwrap_or(false);
    let jsx_single = boolean(config, "jsxSingleQuote").unwrap_or(single);
    let semi = boolean(config, "semi").unwrap_or(true);
    let trailing = string(config, "trailingComma").unwrap_or("all");
    let arrow = string(config, "arrowParens").unwrap_or("always");
    let quote_props = string(config, "quoteProps").unwrap_or("as-needed");
    let bracket_spacing = boolean(config, "bracketSpacing").unwrap_or(true);
    let bracket_same_line = boolean(config, "bracketSameLine").unwrap_or(false);
    let line_endings = match string(config, "endOfLine").unwrap_or("lf") {
        "crlf" => "windows",
        _ => "unix",
    };
    let plugins = config
        .get("plugins")
        .and_then(Value::as_array)
        .map(|plugins| plugins.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let organize = plugins
        .iter()
        .any(|plugin| plugin.contains("organize-imports") || plugin.contains("sort-imports"));
    let tailwind = plugins.iter().any(|plugin| plugin.contains("tailwind"));
    for plugin in &plugins {
        if !plugin.contains("organize-imports")
            && !plugin.contains("sort-imports")
            && !plugin.contains("tailwind")
        {
            warnings.push(format!("unsupported Prettier plugin: {plugin}"));
        }
    }
    let trailing = match trailing {
        "none" => "none",
        "es5" => "es5",
        _ => "all",
    };
    let tailwind_functions = pattern_list(config, "tailwindFunctions", warnings)
        .unwrap_or_else(|| DEFAULT_TAILWIND_FUNCTIONS.to_owned());
    let tailwind_attributes = pattern_list(config, "tailwindAttributes", warnings)
        .unwrap_or_else(|| DEFAULT_TAILWIND_ATTRIBUTES.to_owned());
    let tailwind_stylesheet = string(config, "tailwindStylesheet");
    let tailwind_config = string(config, "tailwindConfig");
    let tailwind_detected = tailwind || tailwind_stylesheet.is_some() || tailwind_config.is_some();
    let canonicalize = boolean(config, "tailwindCanonicalize");
    let preserve_whitespace = boolean(config, "tailwindPreserveWhitespace");
    let preserve_duplicates = boolean(config, "tailwindPreserveDuplicates");

    let mut output = String::new();
    output.push_str("# Migrated from Prettier. Review plugin-specific options.\n\n");
    output.push_str("typescript {\n");
    output.push_str("  enabled               = true\n");
    output.push_str(&format!("  width                 = {width}\n"));
    output.push_str(&format!("  indent                = {indent}\n"));
    output.push_str(&format!(
        "  indent_type           = {}\n",
        if tabs { "tabs" } else { "spaces" }
    ));
    output.push_str(&format!("  line_endings          = {line_endings}\n"));
    output.push_str("  final_newline         = true\n");
    output.push_str(&format!(
        "  quote_style           = {}\n",
        if single { "single" } else { "double" }
    ));
    output.push_str(&format!(
        "  jsx_quote_style       = {}\n",
        if jsx_single { "single" } else { "double" }
    ));
    output.push_str(&format!("  quote_properties      = {quote_props}\n"));
    output.push_str(&format!(
        "  semicolons            = {}\n",
        if semi { "always" } else { "as-needed" }
    ));
    output.push_str(&format!("  trailing_commas       = {trailing}\n"));
    output.push_str(&format!(
        "  arrow_parentheses     = {}\n",
        if arrow == "avoid" {
            "as-needed"
        } else {
            "always"
        }
    ));
    output.push_str(&format!("  bracket_spacing       = {bracket_spacing}\n"));
    output.push_str(&format!("  bracket_same_line     = {bracket_same_line}\n"));
    output.push_str(&format!("  sort_imports          = {organize}\n"));
    push_tailwind_settings(
        &mut output,
        tailwind_detected,
        Some(&tailwind_functions),
        Some(&tailwind_attributes),
        tailwind_stylesheet,
        tailwind_config,
        canonicalize,
        Some(true),
        preserve_whitespace,
        preserve_duplicates,
    );
    output.push_str("}\n\n");
    output.push_str("css {\n  enabled = true\n");
    output.push_str(&format!(
        "  dialect = {}\n",
        if tailwind_detected {
            "tailwindcss"
        } else {
            "auto"
        }
    ));
    output.push_str(&format!("  width = {width}\n  indent = {indent}\n"));
    output.push_str(&format!(
        "  indent_type = {}\n",
        if tabs { "tabs" } else { "spaces" }
    ));
    output.push_str(&format!("  line_endings = {line_endings}\n"));
    output.push_str("  final_newline = true\n");
    output.push_str(&format!(
        "  quotes = {}\n",
        if single { "single" } else { "double" }
    ));
    push_tailwind_settings(
        &mut output,
        tailwind_detected,
        None,
        None,
        tailwind_stylesheet,
        tailwind_config,
        canonicalize,
        Some(true),
        preserve_whitespace,
        preserve_duplicates,
    );
    output.push_str("}\n\n");
    output.push_str("html {\n  enabled = true\n");
    output.push_str(&format!("  width = {width}\n  indent = {indent}\n"));
    output.push_str(&format!(
        "  indent_type = {}\n",
        if tabs { "tabs" } else { "spaces" }
    ));
    output.push_str(&format!("  line_endings = {line_endings}\n"));
    output.push_str("  final_newline = true\n");
    output.push_str(&format!(
        "  quotes = {}\n",
        if single { "single" } else { "double" }
    ));
    push_tailwind_settings(
        &mut output,
        tailwind_detected,
        None,
        if tailwind_detected {
            Some(&tailwind_attributes)
        } else {
            None
        },
        tailwind_stylesheet,
        tailwind_config,
        canonicalize,
        Some(true),
        preserve_whitespace,
        preserve_duplicates,
    );
    output.push_str("}\n\n");
    output
        .push_str("# An explicit language block selects the legacy subset, so keep the shipped\n");
    output.push_str("# default languages enabled. JavaScript stays opt-in.\n");
    for language in [
        "bib", "conf", "env", "ignore", "ini", "json", "latex", "lua", "markdown", "plist", "toml",
        "yaml",
    ] {
        output.push_str(&format!("{language} {{}}\n"));
    }
    output
}

fn number(config: &Map<String, Value>, key: &str) -> Option<usize> {
    config
        .get(key)
        .and_then(Value::as_u64)
        .map(|value| value as usize)
}

fn boolean(config: &Map<String, Value>, key: &str) -> Option<bool> {
    config.get(key).and_then(Value::as_bool)
}

fn string<'a>(config: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    config.get(key).and_then(Value::as_str)
}

const DEFAULT_TAILWIND_FUNCTIONS: &str = "clsx, cn, cva, tv";
const DEFAULT_TAILWIND_ATTRIBUTES: &str = "class, className";

#[allow(clippy::too_many_arguments)]
fn push_tailwind_settings(
    output: &mut String,
    detected: bool,
    functions: Option<&str>,
    attributes: Option<&str>,
    stylesheet: Option<&str>,
    config: Option<&str>,
    canonicalize: Option<bool>,
    apply: Option<bool>,
    preserve_whitespace: Option<bool>,
    preserve_duplicates: Option<bool>,
) {
    output.push_str(&format!(
        "  tailwind              = {}\n",
        if detected { "auto" } else { "off" }
    ));
    output.push_str("  tailwind_order        = auto\n");
    output.push_str("  tailwind_dedupe       = true\n");
    output.push_str("  tailwind_merge        = false\n");
    if let Some(functions) = functions {
        output.push_str(&format!(
            "  tailwind_functions    = {}\n",
            quoted(functions)
        ));
    }
    if let Some(attributes) = attributes {
        output.push_str(&format!(
            "  tailwind_attributes   = {}\n",
            quoted(attributes)
        ));
    }
    if let Some(stylesheet) = stylesheet {
        output.push_str(&format!(
            "  tailwind_stylesheet   = {}\n",
            quoted(stylesheet)
        ));
    }
    if let Some(config) = config {
        output.push_str(&format!("  tailwind_config       = {}\n", quoted(config)));
    }
    if let Some(value) = canonicalize {
        output.push_str(&format!("  tailwind_canonicalize = {value}\n"));
    }
    if let Some(value) = apply {
        output.push_str(&format!("  tailwind_apply        = {value}\n"));
    }
    if let Some(value) = preserve_whitespace {
        output.push_str(&format!("  tailwind_preserve_whitespace = {value}\n"));
    }
    if let Some(value) = preserve_duplicates {
        output.push_str(&format!("  tailwind_preserve_duplicates = {value}\n"));
    }
}

/// Join a `tailwindFunctions` / `tailwindAttributes` array into one setting
/// value.
///
/// Every entry is kept verbatim, including `/.../flags` regexes: `Config::list`
/// splits the value without breaking a pattern apart and every formatter expands
/// the patterns against its own source, so a regex is no longer a reason to drop
/// an entry.
///
/// An entry the config parser rejects is dropped instead, and named in a
/// warning: `dotfmt --migrate prettier > dotfmt.dotfile` is the documented
/// usage, so a migration must never write a dotfile the tool itself refuses to
/// read. Every surviving entry is proven to round-trip through
/// [`Config::apply_setting`], which is the same validation the dotfile reader
/// runs.
fn pattern_list(
    config: &Map<String, Value>,
    key: &str,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let values = config.get(key).and_then(Value::as_array)?;
    let mut entries: Vec<&str> = Vec::new();
    for value in values {
        let Some(entry) = value.as_str() else {
            continue;
        };
        // A broken pattern would make the migrated dotfile fail on its first
        // format run, so it is dropped here rather than emitted.
        let rejected = dotfmt_tailwind::matcher::Pattern::parse(entry)
            .err()
            .or_else(|| {
                let joined = joined_with(&entries, entry);
                Config::default().apply_setting(key, &joined).err()
            });
        if let Some(error) = rejected {
            warnings.push(format!(
                "{key} entry {entry:?} was dropped because the migrated config would be rejected when read: {error}"
            ));
            continue;
        }
        entries.push(entry);
    }
    if entries.is_empty() {
        None
    } else {
        Some(entries.join(", "))
    }
}

/// `entries` plus `entry`, as the dotfile setting value would spell it.
fn joined_with(entries: &[&str], entry: &str) -> String {
    let mut joined = entries.join(", ");
    if !joined.is_empty() {
        joined.push_str(", ");
    }
    joined.push_str(entry);
    joined
}

fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn migrates_tailwind_plugin_settings_and_keeps_regex_patterns() {
        let value = json!({
            "plugins": ["prettier-plugin-tailwindcss"],
            "tailwindStylesheet": "./src/app.css",
            "tailwindConfig": "./tailwind.config.js",
            "tailwindFunctions": ["cn", "/^tw-[a-z]*$/"],
            "tailwindAttributes": ["class", "^data-"],
            "tailwindCanonicalize": true,
            "tailwindPreserveWhitespace": true,
            "tailwindPreserveDuplicates": true
        });
        let config = value.as_object().unwrap();
        let mut warnings = Vec::new();
        let output = render(config, &mut warnings);
        for expected in [
            "  dialect = tailwindcss",
            "  tailwind              = auto",
            // Patterns are kept verbatim; `^data-` is a literal name, not a regex.
            r#"  tailwind_functions    = "cn, /^tw-[a-z]*$/""#,
            r#"  tailwind_attributes   = "class, ^data-""#,
            "  tailwind_stylesheet   = \"./src/app.css\"",
            "  tailwind_config       = \"./tailwind.config.js\"",
            "  tailwind_canonicalize = true",
            "  tailwind_preserve_whitespace = true",
            "  tailwind_preserve_duplicates = true",
        ] {
            assert!(output.contains(expected), "missing {expected}: {output}");
        }
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn invalid_patterns_are_dropped_and_reported() {
        let value = json!({"tailwindFunctions": ["cn", "/(/", "tw"]});
        let mut warnings = Vec::new();
        let output = render(value.as_object().unwrap(), &mut warnings);
        // The invalid entry is gone; the valid ones stay, in order.
        assert!(
            output.contains(r#"  tailwind_functions    = "cn, tw""#),
            "{output}"
        );
        assert!(!output.contains("/(/"), "{output}");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("/(/"), "{warnings:?}");
        assert!(warnings[0].contains("dropped"), "{warnings:?}");
    }

    #[test]
    fn an_entry_is_dropped_unless_the_joined_value_is_accepted() {
        // A comma inside a regex must not split the emitted value into two
        // broken patterns, so the whole joined value is validated, not just the
        // entry on its own.
        let value = json!({"tailwindFunctions": ["cn", "/(/", "/x{1,3}/"]});
        let mut warnings = Vec::new();
        let output = render(value.as_object().unwrap(), &mut warnings);
        assert!(
            output.contains(r#"  tailwind_functions    = "cn, /x{1,3}/""#),
            "{output}"
        );
        assert!(!output.contains("/(/"), "{output}");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        // `quoted` leaves this value untouched, so the emitted text and the
        // validated text are the same string.
        Config::default()
            .apply_setting("functions", "cn, /x{1,3}/")
            .expect("the emitted pattern list is accepted");
    }

    #[test]
    fn generated_config_parses_for_css_html_and_typescript() {
        let value = json!({
            "plugins": ["prettier-plugin-tailwindcss"],
            "tailwindStylesheet": "./src/app.css",
            "tailwindFunctions": ["cn"],
            "tailwindAttributes": ["widget-class"],
            "tailwindCanonicalize": true,
            "tailwindPreserveWhitespace": true,
            "tailwindPreserveDuplicates": true
        });
        let mut warnings = Vec::new();
        let output = render(value.as_object().unwrap(), &mut warnings);
        let directory = tempfile::tempdir().unwrap();
        let config_path = directory.path().join("dotfmt.dotfile");
        fs::write(&config_path, &output).unwrap();
        let resolver =
            dotfmt_core::config::Resolver::with_paths(directory.path().to_path_buf(), None);
        let effective = resolver
            .for_file(&directory.path().join("App.tsx"))
            .expect("generated config parses");

        let typescript = dotfmt_typescript::Config::from_settings(
            effective.settings(dotfmt_core::language::Language::TypeScript),
        )
        .expect("typescript block is valid");
        assert_eq!(typescript.tailwind.functions, vec!["cn".to_owned()]);
        assert_eq!(
            typescript.tailwind.stylesheet.as_deref(),
            Some(std::path::Path::new("./src/app.css"))
        );
        assert!(typescript.tailwind.canonicalize);
        assert!(typescript.tailwind.apply);
        assert!(typescript.tailwind.preserve_whitespace);
        assert!(typescript.tailwind.preserve_duplicates);

        let css = dotfmt_css::Config::from_settings(
            effective.settings(dotfmt_core::language::Language::Css),
        )
        .expect("css block is valid");
        assert_eq!(css.dialect, dotfmt_css::Dialect::Tailwind);
        assert_eq!(
            css.tailwind.stylesheet.as_deref(),
            Some(std::path::Path::new("./src/app.css"))
        );
        assert!(css.tailwind.canonicalize);

        let html = dotfmt_html::Config::from_settings(
            effective.settings(dotfmt_core::language::Language::Html),
        )
        .expect("html block is valid");
        assert!(html.tailwind.canonicalize);
        assert!(html.tailwind.apply);
        assert!(html.tailwind.preserve_whitespace);
        assert!(html.tailwind.preserve_duplicates);
        assert_eq!(html.tailwind.attributes, vec!["widget-class".to_owned()]);
    }

    #[test]
    fn regex_patterns_round_trip_through_the_generated_dotfile() {
        let value = json!({
            "plugins": ["prettier-plugin-tailwindcss"],
            "tailwindFunctions": ["cn", "/^tw[A-Z]\\w*$/"],
            "tailwindAttributes": ["class", "/^data-tw-/"]
        });
        let mut warnings = Vec::new();
        let output = render(value.as_object().unwrap(), &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
        // The migrator writes a dotfile, whose parser hands `\\x` sequences through
        // as escape pairs: emitting `\\w` is what makes the file and the parsed
        // value agree on a single `\\w`.
        assert!(
            output.contains(r#"  tailwind_functions    = "cn, /^tw[A-Z]\\w*$/""#),
            "{output}"
        );
        assert!(
            output.contains(r#"  tailwind_attributes   = "class, /^data-tw-/""#),
            "{output}"
        );

        let directory = tempfile::tempdir().unwrap();
        let config_path = directory.path().join("dotfmt.dotfile");
        fs::write(&config_path, &output).unwrap();
        let resolver =
            dotfmt_core::config::Resolver::with_paths(directory.path().to_path_buf(), None);
        let effective = resolver
            .for_file(&directory.path().join("App.tsx"))
            .expect("generated config parses");
        // `apply_setting` validates every pattern, so a successful parse also
        // proves the emitted text is a pattern `Matchers` can compile.
        let typescript = dotfmt_typescript::Config::from_settings(
            effective.settings(dotfmt_core::language::Language::TypeScript),
        )
        .expect("patterns survive config validation");
        assert_eq!(
            typescript.tailwind.functions,
            vec!["cn".to_owned(), "/^tw[A-Z]\\w*$/".to_owned()]
        );
        let mut compiled =
            dotfmt_tailwind::matcher::Matchers::new(&typescript.tailwind.functions).unwrap();
        assert!(compiled.matches("twCard"));
        assert!(!compiled.matches("xtwCard"));
        assert!(compiled.matches("cn"));
        compiled =
            dotfmt_tailwind::matcher::Matchers::new(&typescript.tailwind.attributes).unwrap();
        assert!(compiled.matches("data-tw-card"));

        // And the emitted text really is what a *literal* comparison sees:
        // `tw$` and `cn` must not be rewritten or dropped.
        let value = json!({
            "plugins": ["prettier-plugin-tailwindcss"],
            "tailwindFunctions": ["cn", "tw$"]
        });
        let mut warnings = Vec::new();
        let output = render(value.as_object().unwrap(), &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(
            output.contains(r#"  tailwind_functions    = "cn, tw$""#),
            "{output}"
        );
    }
}
