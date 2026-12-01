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

/// Tailwind major version used for the built-in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Version {
    /// Read the version from package metadata.
    #[default]
    Auto,
    /// Native v3 order table.
    V3,
    /// Built-in v4 order table.
    V4,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub mode: Mode,
    pub order: OrderSource,
    /// Tailwind major version for the built-in order.
    pub version: Version,
    pub functions: Vec<String>,
    pub attributes: Vec<String>,
    pub dedupe: bool,
    pub merge: bool,
    /// Rewrite class lists to their canonical Tailwind form before sorting.
    pub canonicalize: bool,
    /// Combine equal per-side spacing utilities into their axis or shorthand
    /// form. Modifier of `canonicalize` and implies it.
    pub collapse: bool,
    /// Combine equal logical inline utilities into their axis form. Modifier of
    /// `canonicalize` and implies it.
    pub collapse_logical: bool,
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
            version: Version::Auto,
            functions: default_functions(),
            attributes: default_attributes(),
            dedupe: true,
            merge: false,
            canonicalize: false,
            collapse: false,
            collapse_logical: false,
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

/// Functions whose string arguments hold class lists.
///
/// `twMerge` is absent because it is last-wins conflict resolution: sorting
/// inside `twMerge("p-4 p-2")` would make `p-4` win where `p-2` did.
/// `twJoin` is absent only because it is the sibling of `twMerge`; it is a
/// plain concatenator and carries no such hazard, so it can be re-enabled.
/// `cn` is kept deliberately: it is usually `twMerge(clsx(...))`, so it has the
/// same property, and it is the dominant ecosystem helper. `clsx`, `cva` and
/// `tv` are plain concatenators.
pub fn default_functions() -> Vec<String> {
    ["clsx", "cn", "cva", "tv"]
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

/// Which language formatters read a `tailwind_*` setting.
///
/// A bitflag rather than an enum so [`SETTING_KEYS`] can name the unions
/// directly. `node/packages/dotfmt/generate-settings.ts` parses those names
/// from the literal below and maps each one onto the language crates that may
/// accept the key, so the schema and the parser cannot drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Consumers(u8);

impl Consumers {
    pub const CSS: Self = Self(0b001);
    pub const HTML: Self = Self(0b010);
    pub const TYPESCRIPT: Self = Self(0b100);
    pub const HTML_AND_TYPESCRIPT: Self = Self(Self::HTML.0 | Self::TYPESCRIPT.0);
    pub const ALL: Self = Self(Self::CSS.0 | Self::HTML.0 | Self::TYPESCRIPT.0);

    /// Does this set share a language with `consumer`?
    ///
    /// Language callers pass one flag (`CSS`, `HTML` or `TYPESCRIPT`), so this
    /// is plain membership. [`Consumers::ALL`] shares a bit with every entry,
    /// which is what the [`Config::apply_setting`] wrapper needs.
    pub const fn intersects(self, consumer: Self) -> bool {
        self.0 & consumer.0 != 0
    }
}

/// Every `tailwind_*` key suffix [`Config::apply_setting_for`] accepts, in
/// schema order, with the language formatters that read it. `""` is the bare
/// `tailwind` setting.
///
/// `node/packages/dotfmt/generate-settings.ts` reads this literal, so the
/// schema and the parser cannot drift. `stylesheet` and `config` are absent:
/// they carry a base directory and stay in the language configs.
pub const SETTING_KEYS: &[(&str, Consumers)] = &[
    ("", Consumers::ALL),
    ("order", Consumers::ALL),
    ("version", Consumers::ALL),
    ("dedupe", Consumers::ALL),
    ("merge", Consumers::ALL),
    ("canonicalize", Consumers::ALL),
    ("collapse", Consumers::ALL),
    ("collapse_logical", Consumers::ALL),
    ("apply", Consumers::ALL),
    ("preserve_whitespace", Consumers::ALL),
    ("preserve_duplicates", Consumers::ALL),
    ("functions", Consumers::TYPESCRIPT),
    ("attributes", Consumers::HTML_AND_TYPESCRIPT),
];

impl Config {
    pub fn default_functions() -> Vec<String> {
        default_functions()
    }

    pub fn default_attributes() -> Vec<String> {
        default_attributes()
    }

    /// Split a comma separated setting value with
    /// [`crate::matcher::split_patterns`].
    ///
    /// Commas split only at bracket depth 0 and outside a `/.../flags`
    /// literal, so regex patterns such as `/^tw[A-Z]\w*$/` and `/x{1,3}/i` keep
    /// their commas. The closing rule is shared with
    /// [`crate::matcher::Pattern::parse`], so a valid pattern is never split
    /// into fragments the parser then rejects.
    pub fn list(value: &str) -> Vec<String> {
        crate::matcher::split_patterns(value)
    }

    /// Apply one `tailwind_*` setting if `consumer` reads it.
    ///
    /// `key` is the suffix after `tailwind_` (for example `order` or
    /// `canonicalize`). The full name (`tailwind_order`) is accepted too, so a
    /// caller can forward its raw key unchanged. Returns `Ok(false)` when the
    /// key is not a Tailwind setting **or** when this consumer does not read
    /// it, so the caller can produce its normal unknown-setting error.
    ///
    /// [`SETTING_KEYS`] is the single source of truth for both the accepted
    /// keys and their consumers.
    ///
    /// `stylesheet` and `config` are not handled here: both resolve their path
    /// against the directory of the settings file that declared them, so the
    /// language layer keeps those two arms and sets [`Config::stylesheet_base`]
    /// / [`Config::config_base`] itself.
    ///
    /// | Key | Consumers | Values | Default |
    /// | --- | --- | --- | --- |
    /// | `tailwind` | all | `off`, `on`, `auto`, `true`, `false` | `auto` |
    /// | `tailwind_order` | all | `auto`, `project`, `rust` | `auto` |
    /// | `tailwind_version` | all | `auto`, `3`, `4` | `auto` |
    /// | `tailwind_functions` | TypeScript, JavaScript | comma separated names, `/.../flags` regexes | `clsx`, `cn`, `cva`, `tv` |
    /// | `tailwind_attributes` | HTML, TypeScript, JavaScript | comma separated names, `/.../flags` regexes | built-in attribute names |
    /// | `tailwind_dedupe` | all | `true`, `false` | `true` |
    /// | `tailwind_merge` | all | `true`, `false` | `false` |
    /// | `tailwind_canonicalize` | all | `true`, `false` | `false` |
    /// | `tailwind_collapse` | all | `true`, `false`; implies `tailwind_canonicalize` | `false` |
    /// | `tailwind_collapse_logical` | all | `true`, `false`; implies `tailwind_canonicalize` | `false` |
    /// | `tailwind_apply` | all | `true`, `false` | `true` |
    /// | `tailwind_preserve_whitespace` | all | `true`, `false` | `false` |
    /// | `tailwind_preserve_duplicates` | all | `true`, `false` | `false` |
    pub fn apply_setting_for(
        &mut self,
        consumer: Consumers,
        key: &str,
        value: &str,
    ) -> Result<bool, String> {
        let suffix = setting_suffix(key);
        let accepted = SETTING_KEYS
            .iter()
            .any(|(candidate, consumers)| *candidate == suffix && consumers.intersects(consumer));
        if !accepted {
            return Ok(false);
        }
        let name = setting_name(suffix);
        match suffix {
            "" => {
                self.mode = match value {
                    "off" | "false" => Mode::Off,
                    "on" | "true" => Mode::On,
                    "auto" => Mode::Auto,
                    other => return Err(format!("{name} must be off, on or auto, not {other}")),
                }
            }
            "order" => {
                self.order = match value {
                    "auto" => OrderSource::Auto,
                    "project" => OrderSource::Project,
                    "rust" => OrderSource::Rust,
                    other => {
                        return Err(format!("{name} must be auto, project or rust, not {other}"));
                    }
                }
            }
            "version" => {
                self.version = match value {
                    "auto" => Version::Auto,
                    "3" => Version::V3,
                    "4" => Version::V4,
                    other => return Err(format!("{name} must be auto, 3 or 4, not {other}")),
                }
            }
            "functions" => {
                let patterns = Self::list(value);
                Self::validate_matchers(&patterns)
                    .map_err(|errors| format!("{name}: {}", errors.join("; ")))?;
                self.functions = patterns;
            }
            "attributes" => {
                let patterns = Self::list(value);
                Self::validate_matchers(&patterns)
                    .map_err(|errors| format!("{name}: {}", errors.join("; ")))?;
                self.attributes = patterns;
            }
            "dedupe" => self.dedupe = flag(&name, value)?,
            "merge" => self.merge = flag(&name, value)?,
            "canonicalize" => self.canonicalize = flag(&name, value)?,
            "collapse" => self.collapse = flag(&name, value)?,
            "collapse_logical" => self.collapse_logical = flag(&name, value)?,
            "apply" => self.apply = flag(&name, value)?,
            "preserve_whitespace" => self.preserve_whitespace = flag(&name, value)?,
            "preserve_duplicates" => self.preserve_duplicates = flag(&name, value)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// [`Config::apply_setting_for`] for every consumer.
    ///
    /// The language formatters call [`Config::apply_setting_for`] with their
    /// own [`Consumers`] flag; this wrapper remains for callers that genuinely
    /// handle every key.
    pub fn apply_setting(&mut self, key: &str, value: &str) -> Result<bool, String> {
        self.apply_setting_for(Consumers::ALL, key, value)
    }

    /// Reject `/body/flags` entries that do not compile.
    ///
    /// The compiled matcher is deliberately discarded: [`Config`] must stay
    /// `Clone + PartialEq + Eq`, which a [`regex::Regex`] is not. Callers build
    /// [`crate::matcher::Matchers`] from the stored strings.
    fn validate_matchers(patterns: &[String]) -> Result<(), Vec<String>> {
        crate::matcher::Matchers::new(patterns).map(|_| ())
    }
}

/// Map a raw key to its suffix in [`SETTING_KEYS`].
///
/// `tailwind_order` and `order` both map to `order`; the bare setting arrives
/// as `tailwind` (or an empty key) and maps to `""`. Normalizing `tailwind`
/// here is what makes `tailwind = maybe` report itself as `tailwind`, never as
/// `tailwind_tailwind`.
fn setting_suffix(key: &str) -> &str {
    let suffix = key.strip_prefix("tailwind_").unwrap_or(key);
    if suffix == "tailwind" { "" } else { suffix }
}

fn setting_name(suffix: &str) -> String {
    if suffix.is_empty() {
        "tailwind".to_owned()
    } else {
        format!("tailwind_{suffix}")
    }
}

fn flag(key: &str, value: &str) -> Result<bool, String> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!("{key} must be true or false, not {other}")),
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
        assert_eq!(config.version, Version::Auto);
        assert_eq!(config.functions, ["clsx", "cn", "cva", "tv"]);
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
        assert!(!config.collapse);
        assert!(!config.collapse_logical);
        assert!(config.apply);
        assert!(!config.preserve_whitespace);
        assert!(!config.preserve_duplicates);
    }

    #[test]
    fn defaults_are_exposed_through_the_scaffold_helpers() {
        assert_eq!(Config::default_functions(), default_functions());
        assert_eq!(Config::default_attributes(), default_attributes());
        assert_eq!(default_functions(), ["clsx", "cn", "cva", "tv"]);
    }

    #[test]
    fn list_splits_on_bare_commas() {
        assert_eq!(Config::list("clsx, cn"), ["clsx", "cn"]);
        assert_eq!(Config::list("prettyClassName"), ["prettyClassName"]);
        assert_eq!(
            Config::list("class, [ngClass], v-bind:class"),
            ["class", "[ngClass]", "v-bind:class"]
        );
    }

    #[test]
    fn list_keeps_regex_delimiters_and_their_commas() {
        assert_eq!(Config::list("/^.*Props$/"), ["/^.*Props$/"]);
        assert_eq!(Config::list("/x{1,3}/"), ["/x{1,3}/"]);
        assert_eq!(
            Config::list("clsx, /x{1,3}/i, cn"),
            ["clsx", "/x{1,3}/i", "cn"]
        );
        assert_eq!(
            Config::list("clsx, /^tw[A-Z]\\w*$/"),
            ["clsx", "/^tw[A-Z]\\w*$/"]
        );
        // The closing slash is shared with `Pattern::parse`, so an unescaped
        // slash followed by non-flag text stays inside the body.
        assert_eq!(Config::list("/a/b,c/"), ["/a/b,c/"]);
    }

    #[test]
    fn list_ignores_empty_tokens() {
        assert!(Config::list("").is_empty());
        assert!(Config::list("   ").is_empty());
        assert_eq!(Config::list("clsx,"), ["clsx"]);
        assert_eq!(Config::list(", clsx , , cn,"), ["clsx", "cn"]);
    }

    #[test]
    fn setting_keys_and_apply_setting_agree() {
        // A representative value per documented key and its consumers.
        let values = [
            ("", Consumers::ALL, "on"),
            ("order", Consumers::ALL, "project"),
            ("version", Consumers::ALL, "3"),
            ("dedupe", Consumers::ALL, "false"),
            ("merge", Consumers::ALL, "true"),
            ("canonicalize", Consumers::ALL, "true"),
            ("collapse", Consumers::ALL, "true"),
            ("collapse_logical", Consumers::ALL, "true"),
            ("apply", Consumers::ALL, "false"),
            ("preserve_whitespace", Consumers::ALL, "true"),
            ("preserve_duplicates", Consumers::ALL, "true"),
            ("functions", Consumers::TYPESCRIPT, "/x{1,3}/i, cn"),
            ("attributes", Consumers::HTML_AND_TYPESCRIPT, "class"),
        ];
        let documented: Vec<(&str, Consumers)> = values
            .iter()
            .map(|(key, consumers, _)| (*key, *consumers))
            .collect();
        assert_eq!(
            SETTING_KEYS,
            documented.as_slice(),
            "SETTING_KEYS must list every documented key and consumer"
        );
        for (key, _, value) in values {
            assert!(
                Config::default().apply_setting(key, value).unwrap(),
                "{key} must be accepted"
            );
        }
        let config = Config {
            mode: Mode::Off,
            order: OrderSource::Rust,
            version: Version::V4,
            functions: vec!["className".to_owned()],
            attributes: Vec::new(),
            dedupe: false,
            merge: true,
            canonicalize: true,
            collapse: true,
            collapse_logical: true,
            apply: false,
            preserve_whitespace: true,
            preserve_duplicates: true,
            stylesheet: None,
            stylesheet_base: None,
            config_file: None,
            config_base: None,
        };
        let mut parsed = Config::default();
        for (key, value) in [
            ("tailwind", "off"),
            ("tailwind_order", "rust"),
            ("tailwind_version", "4"),
            ("tailwind_functions", "className"),
            ("tailwind_attributes", ""),
            ("tailwind_dedupe", "false"),
            ("tailwind_merge", "true"),
            ("tailwind_canonicalize", "true"),
            ("tailwind_collapse", "true"),
            ("tailwind_collapse_logical", "true"),
            ("tailwind_apply", "false"),
            ("tailwind_preserve_whitespace", "true"),
            ("tailwind_preserve_duplicates", "true"),
        ] {
            assert!(parsed.apply_setting(key, value).unwrap(), "{key}");
        }
        assert_eq!(parsed, config);
    }

    #[test]
    fn consumers_gate_the_settings_each_language_reads() {
        for (consumer, rejected, accepted) in [
            (
                Consumers::CSS,
                &["functions", "attributes"][..],
                &["canonicalize"][..],
            ),
            (Consumers::HTML, &["functions"][..], &["attributes"][..]),
            (
                Consumers::TYPESCRIPT,
                &[][..],
                &["functions", "attributes"][..],
            ),
        ] {
            for key in rejected {
                assert!(
                    !Config::default()
                        .apply_setting_for(consumer, key, "cn")
                        .unwrap(),
                    "{consumer:?} must not accept {key}"
                );
            }
            for key in accepted {
                let value = match *key {
                    "attributes" => "class",
                    "functions" => "cn",
                    _ => "true",
                };
                assert!(
                    Config::default()
                        .apply_setting_for(consumer, key, value)
                        .unwrap(),
                    "{consumer:?} must accept {key}"
                );
            }
        }
        // Every key documented as `ALL` is accepted by each language consumer.
        for (suffix, _) in SETTING_KEYS {
            if !SETTING_KEYS
                .iter()
                .any(|(candidate, consumers)| candidate == suffix && *consumers == Consumers::ALL)
            {
                continue;
            }
            let value = match *suffix {
                "order" => "auto",
                "version" => "auto",
                "dedupe"
                | "merge"
                | "canonicalize"
                | "collapse"
                | "collapse_logical"
                | "apply"
                | "preserve_whitespace"
                | "preserve_duplicates" => "true",
                _ => "auto",
            };
            for consumer in [Consumers::CSS, Consumers::HTML, Consumers::TYPESCRIPT] {
                assert!(
                    Config::default()
                        .apply_setting_for(consumer, suffix, value)
                        .unwrap(),
                    "{consumer:?} must accept the ALL key {suffix:?}"
                );
            }
        }
    }

    #[test]
    fn apply_setting_rejects_unknown_keys_quietly() {
        for key in [
            "stylesheet",
            "config",
            "theme_order",
            "canonicalize_strict",
            "nope",
            "versions",
            "merging",
        ] {
            assert!(
                !Config::default().apply_setting(key, "true").unwrap(),
                "{key} must not be a Tailwind setting"
            );
        }
    }

    #[test]
    fn apply_setting_reports_the_documented_key_name() {
        assert_eq!(
            Config::default()
                .apply_setting("dedupe", "yes")
                .unwrap_err(),
            "tailwind_dedupe must be true or false, not yes"
        );
        assert_eq!(
            Config::default().apply_setting("", "maybe").unwrap_err(),
            "tailwind must be off, on or auto, not maybe"
        );
        assert_eq!(
            Config::default()
                .apply_setting("tailwind", "maybe")
                .unwrap_err(),
            "tailwind must be off, on or auto, not maybe"
        );
        assert_eq!(
            Config::default().apply_setting("version", "5").unwrap_err(),
            "tailwind_version must be auto, 3 or 4, not 5"
        );
    }

    #[test]
    fn invalid_patterns_leave_the_configured_list_unchanged() {
        let mut config = Config::default();
        let functions = config.functions.clone();
        let error = config.apply_setting("functions", "/(/").unwrap_err();
        assert!(error.starts_with("tailwind_functions"), "{error}");
        assert_eq!(config.functions, functions);

        let mut config = Config::default();
        let attributes = config.attributes.clone();
        let error = config.apply_setting("attributes", "/(/").unwrap_err();
        assert!(error.starts_with("tailwind_attributes"), "{error}");
        assert_eq!(config.attributes, attributes);
    }

    #[test]
    fn apply_setting_rejects_patterns_that_do_not_compile() {
        for (key, value, expected) in [
            ("functions", "/^tw[A-Z]\\w*$/", None),
            ("attributes", "/^data-tw-/", None),
            ("functions", "/(/", Some("tailwind_functions")),
            ("attributes", "/(/", Some("tailwind_attributes")),
            ("attributes", "/x/q", Some("tailwind_attributes")),
            ("functions", "", None),
            ("attributes", "", None),
        ] {
            let mut config = Config::default();
            match expected {
                None => assert!(
                    config.apply_setting(key, value).unwrap(),
                    "{key}={value:?} must be accepted"
                ),
                Some(name) => {
                    let error = config.apply_setting(key, value).unwrap_err();
                    assert!(
                        error.starts_with(name),
                        "{key}={value:?} must name the setting: {error}"
                    );
                    assert!(
                        error.contains(value),
                        "{key}={value:?} must quote the pattern: {error}"
                    );
                }
            }
        }
    }
}
