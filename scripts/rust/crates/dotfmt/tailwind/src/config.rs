use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Off,
    On,
    #[default]
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OrderSource {
    #[default]
    Auto,
    Project,
    Rust,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub mode: Mode,
    pub order: OrderSource,
    pub functions: Vec<String>,
    pub attributes: Vec<String>,
    pub dedupe: bool,
    pub merge: bool,
    /// Rewrite class lists to their canonical Tailwind form before sorting.
    pub canonicalize: bool,
    /// Sort `@apply` class lists while formatting CSS.
    pub apply: bool,
    /// Keep the source whitespace around classes instead of collapsing it.
    pub preserve_whitespace: bool,
    /// Keep duplicate classes even when `dedupe` is enabled.
    pub preserve_duplicates: bool,
    pub stylesheet: Option<PathBuf>,
    pub stylesheet_base: Option<PathBuf>,
    pub config_file: Option<PathBuf>,
    pub config_base: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Auto,
            order: OrderSource::Auto,
            functions: default_functions(),
            attributes: default_attributes(),
            dedupe: true,
            merge: false,
            canonicalize: false,
            apply: true,
            preserve_whitespace: false,
            preserve_duplicates: false,
            stylesheet: None,
            stylesheet_base: None,
            config_file: None,
            config_base: None,
        }
    }
}

pub fn default_functions() -> Vec<String> {
    ["clsx", "cn", "cva", "twMerge", "twJoin", "tv"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// Class-bearing attributes recognised without extra configuration.
pub fn default_attributes() -> Vec<String> {
    [
        "class",
        "className",
        ":class",
        "v-bind:class",
        "[ngClass]",
        "ngClass",
        "class:list",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

impl Config {
    pub fn default_functions() -> Vec<String> {
        default_functions()
    }

    pub fn default_attributes() -> Vec<String> {
        default_attributes()
    }

    pub fn list(value: &str) -> Vec<String> {
        value
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_documented_tailwind_contract() {
        let config = Config::default();
        assert_eq!(config.mode, Mode::Auto);
        assert_eq!(config.order, OrderSource::Auto);
        assert_eq!(
            config.functions,
            ["clsx", "cn", "cva", "twMerge", "twJoin", "tv"]
        );
        assert_eq!(
            config.attributes,
            [
                "class",
                "className",
                ":class",
                "v-bind:class",
                "[ngClass]",
                "ngClass",
                "class:list",
            ]
        );
        assert!(config.dedupe);
        assert!(!config.merge);
        assert!(!config.canonicalize);
        assert!(config.apply);
        assert!(!config.preserve_whitespace);
        assert!(!config.preserve_duplicates);
    }

    #[test]
    fn defaults_are_exposed_through_the_scaffold_helpers() {
        assert_eq!(Config::default_functions(), default_functions());
        assert_eq!(Config::default_attributes(), default_attributes());
    }
}
