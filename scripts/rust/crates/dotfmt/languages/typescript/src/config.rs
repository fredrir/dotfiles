use std::collections::BTreeSet;

use dotfmt_core::config::Settings;
use dotfmt_core::diagnostic::Diagnostic;
use dotfmt_core::edit::{Fix, FixMode as CoreFixMode};
use oxc_formatter::{
    ArrowParentheses, AttributePosition, BracketSameLine, BracketSpacing, Expand, JsdocOptions,
    QuoteProperties, QuoteStyle, Semicolons, SortImportsOptions, TrailingCommas,
};

use crate::dialect::Dialect;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IndentType {
    #[default]
    Spaces,
    Tabs,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEndings {
    #[default]
    Unix,
    Windows,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixMode {
    #[default]
    Off,
    Safe,
    Unsafe,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FixSelection {
    pub safe: bool,
    pub r#unsafe: bool,
    pub remove_unused_imports: bool,
    pub remove_unused_exports: bool,
    pub remove_unused_locals: bool,
    pub remove_unused_parameters: bool,
    pub convert_type_only_imports: bool,
    pub organize_imports: bool,
}

impl FixSelection {
    fn preset(mode: FixMode) -> Self {
        let mut selection = Self::default();
        match mode {
            FixMode::Off => {}
            FixMode::Safe => {
                selection.remove_unused_imports = true;
                selection.convert_type_only_imports = true;
                selection.organize_imports = true;
            }
            FixMode::Unsafe => {
                selection.remove_unused_imports = true;
                selection.convert_type_only_imports = true;
                selection.organize_imports = true;
                selection.remove_unused_locals = true;
            }
        }
        selection
    }

    fn with_config(mut self, config: &Config) -> Self {
        self.remove_unused_imports |= config.remove_unused_imports;
        self.remove_unused_exports |= config.remove_unused_exports;
        self.remove_unused_locals |= config.remove_unused_locals || config.remove_impure_locals;
        self.convert_type_only_imports |= config.convert_type_only_imports;
        self.organize_imports |= config.organize_imports;
        self.safe =
            self.remove_unused_imports || self.convert_type_only_imports || self.organize_imports;
        self.r#unsafe = self.remove_unused_exports || self.remove_unused_locals;
        self
    }

    pub fn selects(&self, code: Option<&str>, kind: &str) -> bool {
        if kind.contains("organizeImports") {
            return self.organize_imports;
        }
        match code {
            Some("unused-import") => self.remove_unused_imports,
            Some("type-only-import") => self.convert_type_only_imports,
            Some("unused-variable" | "unused-class-member") => self.remove_unused_locals,
            Some("unused-parameter" | "unused-type-parameter") => self.remove_unused_parameters,
            Some("unused-export") => self.remove_unused_exports,
            _ => false,
        }
    }

    pub fn selects_fix(&self, fix: &Fix) -> bool {
        self.selects(
            fix.finding.as_ref().map(|finding| finding.code.as_str()),
            &fix.kind,
        )
    }
}

impl dotfmt_core::edit::FixSelection for FixSelection {
    fn selects(&self, fix: &Fix) -> bool {
        self.selects_fix(fix)
    }
}

impl From<CoreFixMode> for FixMode {
    fn from(mode: CoreFixMode) -> Self {
        match mode {
            CoreFixMode::None => Self::Off,
            CoreFixMode::Safe => Self::Safe,
            CoreFixMode::Unsafe => Self::Unsafe,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub indent: usize,
    pub indent_type: IndentType,
    pub width: usize,
    pub final_newline: bool,
    pub line_endings: LineEndings,
    pub quote_style: QuoteStyle,
    pub jsx_quote_style: QuoteStyle,
    pub quote_properties: QuoteProperties,
    pub semicolons: Semicolons,
    pub trailing_commas: TrailingCommas,
    pub arrow_parentheses: ArrowParentheses,
    pub bracket_spacing: bool,
    pub bracket_same_line: bool,
    pub attribute_position: AttributePosition,
    pub expand: Expand,
    pub jsdoc: bool,
    pub embedded_css: bool,
    pub sort_imports: bool,
    pub import_order: SortOrder,
    pub import_internal: Vec<String>,
    pub import_side_effects: bool,
    pub import_newlines: bool,
    pub import_partition_by_newline: bool,
    pub import_partition_by_comment: bool,
    pub import_groups: Option<Vec<Vec<oxc_formatter::GroupEntry>>>,
    pub tailwind: dotfmt_tailwind::Config,
    pub fixes: FixMode,
    pub remove_unused_imports: bool,
    pub remove_unused_exports: bool,
    pub remove_unused_locals: bool,
    pub remove_impure_locals: bool,
    pub remove_unused_parameters: bool,
    pub convert_type_only_imports: bool,
    pub organize_imports: bool,
    pub type_aware: bool,
    pub verify: bool,
    pub dialect: Dialect,
    pub tailwind_sorter: Option<dotfmt_tailwind::Sorter>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    Asc,
    Desc,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            indent: 2,
            indent_type: IndentType::Spaces,
            width: 80,
            final_newline: true,
            line_endings: LineEndings::Unix,
            quote_style: QuoteStyle::Double,
            jsx_quote_style: QuoteStyle::Double,
            quote_properties: QuoteProperties::AsNeeded,
            semicolons: Semicolons::Always,
            trailing_commas: TrailingCommas::All,
            arrow_parentheses: ArrowParentheses::Always,
            bracket_spacing: true,
            bracket_same_line: false,
            attribute_position: AttributePosition::Auto,
            expand: Expand::Auto,
            jsdoc: false,
            embedded_css: true,
            sort_imports: false,
            import_order: SortOrder::Asc,
            import_internal: vec!["~/".to_owned(), "@/".to_owned()],
            import_side_effects: false,
            import_newlines: true,
            import_partition_by_newline: false,
            import_partition_by_comment: false,
            import_groups: None,
            tailwind: dotfmt_tailwind::Config::default(),
            fixes: FixMode::Off,
            remove_unused_imports: false,
            remove_unused_exports: false,
            remove_unused_locals: false,
            remove_impure_locals: false,
            remove_unused_parameters: false,
            convert_type_only_imports: false,
            organize_imports: false,
            type_aware: true,
            verify: true,
            dialect: Dialect::Auto,
            tailwind_sorter: None,
        }
    }
}

impl Config {
    pub fn from_settings(settings: &Settings) -> Result<Self, Diagnostic> {
        let mut config = Self::default();
        for (key, setting) in settings {
            config
                .set(key, &setting.value, setting.global, &setting.source)
                .map_err(|error| setting.error(error))?;
        }
        Ok(config)
    }

    fn set(
        &mut self,
        key: &str,
        value: &str,
        global: bool,
        source: &std::path::Path,
    ) -> Result<(), String> {
        match key {
            "indent" if global => {
                if let Some(indent) = clamped(value, 0, 24) {
                    self.indent = indent;
                }
            }
            "indent" => self.indent = number(key, value, 0, 24)?,
            "indent_type" => {
                self.indent_type = match value {
                    "spaces" => IndentType::Spaces,
                    "tabs" => IndentType::Tabs,
                    other => {
                        return Err(format!("indent_type must be spaces or tabs, not {other}"));
                    }
                }
            }
            "width" if global => {
                if let Some(width) = clamped(value, 1, 320) {
                    self.width = width;
                }
            }
            "width" => self.width = number(key, value, 1, 320)?,
            "final_newline" => self.final_newline = flag(key, value)?,
            "line_endings" => {
                self.line_endings = match value {
                    "unix" | "lf" => LineEndings::Unix,
                    "windows" | "crlf" => LineEndings::Windows,
                    other => {
                        return Err(format!("line_endings must be unix or windows, not {other}"));
                    }
                }
            }
            "quote_style" => {
                self.quote_style = match value {
                    "double" | "auto" | "auto-prefer-double" => QuoteStyle::Double,
                    "single" | "auto-prefer-single" => QuoteStyle::Single,
                    other => {
                        return Err(format!(
                            "quote_style must be double, single, auto, auto-prefer-double or auto-prefer-single, not {other}"
                        ));
                    }
                }
            }
            "jsx_quote_style" => {
                self.jsx_quote_style = match value {
                    "double" => QuoteStyle::Double,
                    "single" => QuoteStyle::Single,
                    other => {
                        return Err(format!(
                            "jsx_quote_style must be double or single, not {other}"
                        ));
                    }
                }
            }
            "quote_properties" => {
                self.quote_properties = match value {
                    "as-needed" | "as_needed" => QuoteProperties::AsNeeded,
                    "preserve" => QuoteProperties::Preserve,
                    "consistent" => QuoteProperties::Consistent,
                    other => {
                        return Err(format!(
                            "quote_properties must be as-needed, preserve or consistent, not {other}"
                        ));
                    }
                }
            }
            "semicolons" => {
                self.semicolons = match value {
                    "always" => Semicolons::Always,
                    "as-needed" | "as_needed" => Semicolons::AsNeeded,
                    other => {
                        return Err(format!(
                            "semicolons must be always or as-needed, not {other}"
                        ));
                    }
                }
            }
            "trailing_commas" => {
                self.trailing_commas = match value {
                    "all" => TrailingCommas::All,
                    "es5" => TrailingCommas::Es5,
                    "none" => TrailingCommas::None,
                    other => {
                        return Err(format!(
                            "trailing_commas must be all, es5 or none, not {other}"
                        ));
                    }
                }
            }
            "arrow_parentheses" => {
                self.arrow_parentheses = match value {
                    "always" => ArrowParentheses::Always,
                    "as-needed" | "as_needed" => ArrowParentheses::AsNeeded,
                    other => {
                        return Err(format!(
                            "arrow_parentheses must be always or as-needed, not {other}"
                        ));
                    }
                }
            }
            "bracket_spacing" => self.bracket_spacing = flag(key, value)?,
            "bracket_same_line" => self.bracket_same_line = flag(key, value)?,
            "attribute_position" => {
                self.attribute_position = match value {
                    "auto" => AttributePosition::Auto,
                    "multiline" => AttributePosition::Multiline,
                    other => {
                        return Err(format!(
                            "attribute_position must be auto or multiline, not {other}"
                        ));
                    }
                }
            }
            "expand" | "object_wrap" => {
                self.expand = match value {
                    "auto" | "preserve" => Expand::Auto,
                    "never" | "collapse" => Expand::Never,
                    other => {
                        return Err(format!(
                            "{key} must be auto/preserve or never/collapse, not {other}"
                        ));
                    }
                }
            }
            "jsdoc" => self.jsdoc = flag(key, value)?,
            "embedded_css" => self.embedded_css = flag(key, value)?,
            "sort_imports" => self.sort_imports = flag(key, value)?,
            "import_order" => {
                self.import_order = match value {
                    "asc" | "ascending" => SortOrder::Asc,
                    "desc" | "descending" => SortOrder::Desc,
                    other => return Err(format!("import_order must be asc or desc, not {other}")),
                }
            }
            "import_internal" => self.import_internal = dotfmt_tailwind::Config::list(value),
            "import_side_effects" => self.import_side_effects = flag(key, value)?,
            "import_newlines" => self.import_newlines = flag(key, value)?,
            "import_partition_by_newline" => self.import_partition_by_newline = flag(key, value)?,
            "import_partition_by_comment" => self.import_partition_by_comment = flag(key, value)?,
            "import_groups" => {
                if value.trim().is_empty()
                    || matches!(value, "default" | "perfectionist" | "biome" | "none")
                {
                    self.import_groups = None;
                } else {
                    let groups = value
                        .split('|')
                        .map(|group| {
                            group
                                .split('+')
                                .map(|entry| oxc_formatter::GroupEntry::parse(entry.trim()))
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>();
                    let probe = SortImportsOptions {
                        groups: groups.clone(),
                        ..SortImportsOptions::default()
                    };
                    probe.validate()?;
                    self.import_groups = Some(groups);
                }
            }
            // `stylesheet` and `config` carry the declaring file's directory as
            // their base, so they stay here instead of in `apply_setting`.
            "tailwind_stylesheet" => {
                self.tailwind.stylesheet = Some(value.into());
                self.tailwind.stylesheet_base = setting_base(global, source);
            }
            "tailwind_config" => {
                self.tailwind.config_file = Some(value.into());
                self.tailwind.config_base = setting_base(global, source);
            }
            "fixes" => {
                self.fixes = match value {
                    "off" | "none" => FixMode::Off,
                    "safe" => FixMode::Safe,
                    "unsafe" | "all" => FixMode::Unsafe,
                    other => return Err(format!("fixes must be off, safe or unsafe, not {other}")),
                }
            }
            "remove_unused_imports" => self.remove_unused_imports = flag(key, value)?,
            "remove_unused_exports" => self.remove_unused_exports = flag(key, value)?,
            "remove_unused_locals" => self.remove_unused_locals = flag(key, value)?,
            "remove_impure_locals" => self.remove_impure_locals = flag(key, value)?,
            "remove_unused_parameters" => self.remove_unused_parameters = flag(key, value)?,
            "convert_type_only_imports" => self.convert_type_only_imports = flag(key, value)?,
            "organize_imports" => self.organize_imports = flag(key, value)?,
            "type_aware" => self.type_aware = flag(key, value)?,
            "verify" => self.verify = flag(key, value)?,
            "dialect" => self.dialect = Dialect::parse(value, true)?,
            other => {
                if !self.tailwind.apply_setting_for(
                    dotfmt_tailwind::config::Consumers::TYPESCRIPT,
                    other,
                    value,
                )? {
                    return Err(format!("unknown setting: {other}"));
                }
            }
        }
        Ok(())
    }

    /// oxc options for this config, without a source file.
    ///
    /// `/.../flags` entries in `tailwind.functions` / `tailwind.attributes` are
    /// passed through unresolved: oxc compares literal names only. Formatting a
    /// file goes through this crate's `format`, which expands them per file via
    /// `config::tailwind_names`.
    pub fn js_options(&self) -> oxc_formatter::JsFormatOptions {
        oxc_formatter::JsFormatOptions {
            indent_style: match self.indent_type {
                IndentType::Spaces => oxc_formatter_core::IndentStyle::Space,
                IndentType::Tabs => oxc_formatter_core::IndentStyle::Tab,
            },
            indent_width: oxc_formatter_core::IndentWidth::try_from(self.indent as u8)
                .unwrap_or_default(),
            line_ending: oxc_formatter_core::LineEnding::Lf,
            line_width: oxc_formatter_core::LineWidth::try_from(self.width as u16)
                .unwrap_or_default(),
            quote_style: self.quote_style,
            jsx_quote_style: self.jsx_quote_style,
            quote_properties: self.quote_properties,
            trailing_commas: self.trailing_commas,
            semicolons: self.semicolons,
            arrow_parentheses: self.arrow_parentheses,
            bracket_spacing: BracketSpacing::from(self.bracket_spacing),
            bracket_same_line: BracketSameLine::from(self.bracket_same_line),
            attribute_position: self.attribute_position,
            expand: self.expand,
            sort_imports: self.sort_imports.then(|| self.sort_imports_options()),
            sort_tailwindcss: self.tailwind_enabled().then(|| {
                oxc_formatter::SortTailwindcssOptions {
                    functions: self.tailwind.functions.clone(),
                    attributes: self.tailwind.attributes.clone(),
                    preserve_whitespace: self.tailwind.preserve_whitespace,
                }
            }),
            jsdoc: self.jsdoc.then(JsdocOptions::default),
            ..Default::default()
        }
    }

    fn sort_imports_options(&self) -> SortImportsOptions {
        let mut options = SortImportsOptions {
            partition_by_newline: self.import_partition_by_newline,
            partition_by_comment: self.import_partition_by_comment,
            sort_side_effects: self.import_side_effects,
            order: match self.import_order {
                SortOrder::Asc => oxc_formatter::SortOrder::Asc,
                SortOrder::Desc => oxc_formatter::SortOrder::Desc,
            },
            newlines_between: self.import_newlines,
            internal_pattern: self.import_internal.clone(),
            ..SortImportsOptions::default()
        };
        if let Some(groups) = &self.import_groups {
            options.groups = groups.clone();
        }
        options
    }

    pub fn js_options_for_path(&self, path: &std::path::Path) -> oxc_formatter::JsFormatOptions {
        let mut options = self.js_options();
        if let Some(sort) = &mut options.sort_imports
            && let Some(patterns) = crate::tsconfig::import_patterns(path)
        {
            for pattern in patterns {
                if !sort.internal_pattern.contains(&pattern) {
                    sort.internal_pattern.push(pattern);
                }
            }
        }
        options
    }

    pub fn tailwind_enabled(&self) -> bool {
        !matches!(self.tailwind.mode, dotfmt_tailwind::Mode::Off)
    }

    pub fn format_fix_selection(&self) -> Option<FixSelection> {
        self.fix_selection(self.fixes)
    }

    pub fn requested_fix_selection(&self, mode: CoreFixMode) -> Option<FixSelection> {
        self.fix_selection(mode.into())
    }

    fn fix_selection(&self, mode: FixMode) -> Option<FixSelection> {
        let selection = FixSelection::preset(mode).with_config(self);
        (selection.safe || selection.r#unsafe).then_some(selection)
    }
}

/// Literal Tailwind function and attribute names for one file, after expanding
/// the configured regex patterns.
///
/// A `None` field means "the configured list is already literal": no entry of
/// that kind was a regex, so nothing had to be expanded.
#[derive(Clone, Debug, Default)]
pub(crate) struct TailwindNames {
    functions: Option<Vec<String>>,
    attributes: Option<Vec<String>>,
}

impl TailwindNames {
    /// The function names oxc must match against.
    pub(crate) fn functions<'a>(&'a self, config: &'a dotfmt_tailwind::Config) -> &'a [String] {
        self.functions.as_deref().unwrap_or(&config.functions)
    }

    /// The attribute names oxc must match against.
    pub(crate) fn attributes<'a>(&'a self, config: &'a dotfmt_tailwind::Config) -> &'a [String] {
        self.attributes.as_deref().unwrap_or(&config.attributes)
    }

    /// Overwrite the pattern lists in `sort` with the expanded literals.
    pub(crate) fn apply(&self, sort: &mut oxc_formatter::SortTailwindcssOptions) {
        if let Some(functions) = &self.functions {
            sort.functions = functions.clone();
        }
        if let Some(attributes) = &self.attributes {
            sort.attributes = attributes.clone();
        }
    }
}

/// Expand `/.../flags` entries of `config.functions` / `config.attributes`
/// into the literal names oxc can compare against.
///
/// oxc's Tailwind matcher lives inside the pinned `oxc_formatter` dependency
/// and takes `Vec<String>` compared with `==`, so a regex can only be honoured
/// by resolving it here, against identifiers harvested from this file's source,
/// before the options reach the formatter.
///
/// Returns `None` when no entry is a regex, which is the common case: the caller
/// then leaves the configured lists untouched and the harvest never runs.
pub(crate) fn tailwind_names(
    config: &dotfmt_tailwind::Config,
    source: &str,
) -> Option<TailwindNames> {
    let functions = has_regex(&config.functions);
    let attributes = has_regex(&config.attributes);
    if !functions && !attributes {
        return None;
    }
    let identifiers = identifiers_in(source);
    Some(TailwindNames {
        functions: functions.then(|| expand(&config.functions, &identifiers)),
        attributes: attributes.then(|| expand(&config.attributes, &identifiers)),
    })
}

fn has_regex(patterns: &[String]) -> bool {
    patterns.iter().any(|pattern| is_regex_pattern(pattern))
}

/// Mirrors [`dotfmt_tailwind::matcher::Pattern::parse`]'s delimiter rule: an
/// entry is a regex iff it starts with `/` and a later `/` closes the body.
/// Kept local because the alternative, parsing, would compile every pattern
/// just to classify it.
fn is_regex_pattern(pattern: &str) -> bool {
    let pattern = pattern.trim_ascii();
    pattern.starts_with('/') && pattern.rfind('/').is_some_and(|close| close > 0)
}

/// Compile `patterns` and expand them against `identifiers`.
///
/// A dotfile goes through `Config::apply_setting`, which already rejects an
/// invalid pattern with a configuration diagnostic, so a compile failure here
/// means a `Config` was built in code. Degrade to the non-regex entries instead
/// of failing the file: sorting fewer names is honest, panicking is not.
fn expand(patterns: &[String], identifiers: &[String]) -> Vec<String> {
    match dotfmt_tailwind::matcher::Matchers::new(patterns) {
        Ok(matchers) => matchers.expand(identifiers),
        Err(errors) => {
            crate::format::warn_log(format_args!(
                "ignoring {} invalid tailwind pattern(s) for this file: {}",
                errors.len(),
                errors.join("; ")
            ));
            patterns
                .iter()
                .filter(|pattern| !is_regex_pattern(pattern))
                .cloned()
                .collect()
        }
    }
}

/// Identifier-shaped tokens in `source`.
///
/// oxc consults the configured lists at exactly two positions: the root
/// identifier of a call's callee and a JSX attribute name. So harvesting a
/// **superset** is safe — a name that never appears at those positions costs one
/// string comparison — while a subset would silently lose sorting. Everything
/// that looks like a name is collected: keywords, object keys, identifiers
/// inside class strings.
///
/// Two shapes need care:
///
/// - JS identifiers (`twCard`) reach the callee-root check.
/// - JSX attribute names may be `:`/`-`-joined (`v-bind:class`,
///   `data-tw-card`). Those are collected whole *and* split on `:`/`-`, so a
///   pattern can match the full attribute name or a single segment of it, and a
///   name after a `:` or `.` separator is not lost to the prefix.
fn identifiers_in(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut index = 0;
    while index < bytes.len() {
        if !continues_name(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && continues_name(bytes[index]) {
            index += 1;
        }
        let run = &source[start..index];
        seen.insert(run);
        if run.contains([':', '-']) {
            seen.extend(run.split([':', '-']).filter(|part| !part.is_empty()));
        }
    }
    seen.into_iter().map(str::to_owned).collect()
}

/// Bytes that may appear inside a harvested name. `-` and `:` join JSX
/// attribute segments; bytes `>= 0x80` keep multi-byte identifiers in one piece.
/// Every rejected byte is ASCII, so each slice of `source` above lands on a
/// `char` boundary.
fn continues_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'-' | b':') || byte >= 0x80
}

fn setting_base(global: bool, source: &std::path::Path) -> Option<std::path::PathBuf> {
    (!global).then(|| {
        source
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf()
    })
}

fn flag(key: &str, value: &str) -> Result<bool, String> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!("{key} must be true or false, not {other}")),
    }
}

fn clamped(value: &str, minimum: usize, maximum: usize) -> Option<usize> {
    value
        .parse::<usize>()
        .ok()
        .map(|number| number.clamp(minimum, maximum))
}

fn number(key: &str, value: &str, minimum: usize, maximum: usize) -> Result<usize, String> {
    let number: usize = value
        .parse()
        .map_err(|_| format!("{key} must be a number, not {value}"))?;
    if (minimum..=maximum).contains(&number) {
        Ok(number)
    } else {
        Err(format!("{key} must be between {minimum} and {maximum}"))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Config;

    #[test]
    fn tailwind_defaults_flow_into_formatter_options() {
        let config = Config::default();
        let options = config
            .js_options()
            .sort_tailwindcss
            .expect("tailwind sorting should be enabled by default");
        assert_eq!(
            options.functions,
            dotfmt_tailwind::config::default_functions()
        );
        assert_eq!(options.attributes, config.tailwind.attributes);
        assert!(!options.preserve_whitespace);
    }

    #[test]
    fn tailwind_preserve_options_are_applied() {
        let mut config = Config::default();
        for (key, value) in [
            ("tailwind_canonicalize", "true"),
            ("tailwind_apply", "false"),
            ("tailwind_preserve_whitespace", "true"),
            ("tailwind_preserve_duplicates", "true"),
        ] {
            config
                .set(key, value, true, Path::new("dotfmt.dotfile"))
                .unwrap();
        }
        assert!(config.tailwind.canonicalize);
        assert!(!config.tailwind.apply);
        assert!(config.tailwind.preserve_whitespace);
        assert!(config.tailwind.preserve_duplicates);
        assert!(
            config
                .js_options()
                .sort_tailwindcss
                .expect("tailwind options")
                .preserve_whitespace
        );
    }
}
