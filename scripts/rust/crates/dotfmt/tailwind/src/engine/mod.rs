//! Native, dependency-free Tailwind CSS ordering and canonicalization.
//!
//! This module is the no-Node execution path. The v4 implementation is ported
//! from Biome's Tailwind v4 engine (MIT/Apache-2.0); the v3 order is a native
//! table generated from official Tailwind 3.4.17 (see `preset_v3`). The public
//! surface is the contract every other layer builds against.

use std::sync::Arc;

use biome_rowan::NodeCache;
use biome_tailwind_parser::parse_tailwind_with_options;

use crate::project::ThemeModel;

mod arbitrary_value_match;
mod candidate;
mod candidate_properties;
mod design_system;
mod preset;
mod preset_types;
mod preset_v3;
mod sort;
mod sort_variants;
mod v3_order;
mod variants;

pub(crate) use candidate::{CandidatePlacement, Signature};
pub use candidate_properties::CandidateProperties;
pub use design_system::{PrefixStyle, TailwindDesignSystem};
pub use preset::THEME_COLOR_VALUES;
pub use sort::{SortOutcome, SortedClass};
pub(crate) use variants::VariantKey;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineOptions {
    pub prefix: Option<String>,
    pub important: bool,
    /// Tailwind major version; `Some(3)` selects the built-in v3 design system.
    /// [`NativeEngine::from_theme`] falls back to the theme's detected version.
    pub version: Option<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("{0}")]
    Message(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EngineOrigin {
    /// The checked-in Tailwind v4 preset, without project customizations.
    #[default]
    Builtin,
    /// A design system built from a project stylesheet (`@theme`, `@utility`,
    /// `@custom-variant`).
    Project,
    /// A design system that is known to be incomplete: JavaScript config or
    /// plugins were skipped, or the design system is Tailwind v3, whose default
    /// config can always be extended by a `tailwind.config.js`.
    ProjectPartial,
}

#[derive(Clone, Debug)]
pub struct NativeEngine {
    design: Arc<TailwindDesignSystem>,
    options: EngineOptions,
    origin: EngineOrigin,
    /// Set by [`NativeEngine::mark_theme_variables_unprovable`]: the project
    /// theme exists but its variables could not be read, so value questions
    /// must stay conservative.
    theme_variables_unprovable: bool,
    /// Set by [`NativeEngine::mark_utilities_unprovable`]: the project theme
    /// exists but its `@utility` definitions could not be read, so every root
    /// may be a project utility.
    utilities_unprovable: bool,
}

impl Default for NativeEngine {
    fn default() -> Self {
        Self::default_v4()
    }
}

impl NativeEngine {
    /// The built-in Tailwind CSS v4 design system.
    pub fn default_v4() -> Self {
        Self {
            design: Arc::new(TailwindDesignSystem::default()),
            options: EngineOptions::default(),
            origin: EngineOrigin::Builtin,
            theme_variables_unprovable: false,
            utilities_unprovable: false,
        }
    }

    /// The built-in Tailwind CSS v3 design system.
    ///
    /// Its order is native and needs no JavaScript. The origin is
    /// [`EngineOrigin::ProjectPartial`] because a v3 `tailwind.config.js` can
    /// still change the design system, which this engine cannot read.
    pub fn v3() -> Self {
        Self {
            design: Arc::new(TailwindDesignSystem::v3()),
            options: EngineOptions {
                version: Some(3),
                ..EngineOptions::default()
            },
            origin: EngineOrigin::ProjectPartial,
            theme_variables_unprovable: false,
            utilities_unprovable: false,
        }
    }

    /// Build the design system from a project stylesheet model.
    ///
    /// The version is `options.version` when set, else the theme's detected
    /// version. `Some(3)` builds the built-in v3 order, anything else the v4
    /// one.
    pub fn from_theme(theme: &ThemeModel, options: EngineOptions) -> Result<Self, EngineError> {
        let version = options.version.or(theme.version);
        let mut design = if version == Some(3) {
            TailwindDesignSystem::from_theme_v3(theme)?
        } else {
            TailwindDesignSystem::from_theme(theme)?
        };
        if options.prefix.is_some() {
            design.set_prefix(options.prefix.clone());
        }
        if options.important {
            design.set_important(true);
        }
        Ok(Self {
            design: Arc::new(design),
            options: EngineOptions { version, ..options },
            // A v3 design system is incomplete by construction: its
            // `tailwind.config.js` is never executed.
            origin: if version == Some(3) {
                EngineOrigin::ProjectPartial
            } else {
                EngineOrigin::Project
            },
            theme_variables_unprovable: false,
            utilities_unprovable: false,
        })
    }

    /// Mark this engine's design system as known-incomplete (a `@plugin` or
    /// `@config` was found but JavaScript is never executed).
    pub fn mark_partial(mut self) -> Self {
        self.origin = EngineOrigin::ProjectPartial;
        self
    }

    /// Mark the whole project theme as unreadable while its existence is
    /// known: both [`Self::mark_theme_variables_unprovable`] and
    /// [`Self::mark_utilities_unprovable`].
    ///
    /// This is the "everything is unknown" hammer for a caller that genuinely
    /// knows nothing about the theme. A caller that dropped only one half of a
    /// discovered theme must use the matching half marker instead, so the
    /// other half keeps answering exactly. The origin is left untouched;
    /// combine with [`Self::mark_partial`] when the design system is also
    /// incomplete.
    pub fn mark_theme_unprovable(mut self) -> Self {
        self.theme_variables_unprovable = true;
        self.utilities_unprovable = true;
        self
    }

    /// Mark the project theme's *variables* as unreadable.
    ///
    /// The value questions ([`Self::theme_value`],
    /// [`Self::spacing_overridden`], [`Self::spacing_scale`]) answer
    /// conservatively, while `@utility` presence stays exact. A caller that
    /// dropped the discovered `theme` list but kept the `utilities` list uses
    /// this marker alone.
    pub fn mark_theme_variables_unprovable(mut self) -> Self {
        self.theme_variables_unprovable = true;
        self
    }

    /// Mark the project theme's *utilities* as unreadable.
    ///
    /// [`Self::is_project_utility`] answers `true` for every root, while the
    /// value accessors stay exact. A caller that dropped the discovered
    /// `utilities` list but kept the `theme` list uses this marker alone.
    pub fn mark_utilities_unprovable(mut self) -> Self {
        self.utilities_unprovable = true;
        self
    }

    /// Whether either half of the project theme is known to exist but not
    /// readable.
    pub fn theme_unprovable(&self) -> bool {
        self.theme_variables_unprovable || self.utilities_unprovable
    }

    /// Whether this engine uses the checked-in built-in preset only.
    pub fn is_builtin(&self) -> bool {
        self.origin == EngineOrigin::Builtin
    }

    pub fn origin(&self) -> EngineOrigin {
        self.origin
    }

    pub fn options(&self) -> &EngineOptions {
        &self.options
    }

    /// The design system this engine orders with.
    pub fn design(&self) -> &TailwindDesignSystem {
        &self.design
    }

    /// Sort a whitespace-separated Tailwind class list.
    ///
    /// Known classes are placed in the design system's generated CSS order.
    /// Unknown classes keep their input order ahead of them, the spread markers
    /// `...` and `…` stay last, and duplicates are removed only for known
    /// candidates.
    pub fn sort_list(&self, list: &str, dedupe: bool) -> String {
        self.sort_candidates(list, dedupe).join()
    }

    /// Sort a class list and return per-candidate details.
    ///
    /// `had_unknown` lets the sorter apply the conservative fallback without
    /// parsing the list twice.
    pub fn sort_candidates(&self, list: &str, dedupe: bool) -> SortOutcome {
        if self.design.version() == Some(3) {
            let prefix = self.design.concatenated_prefix();
            return sort::sort_v3_tokens(list, &self.design, dedupe, prefix.as_deref());
        }
        if let Some(prefix) = self.design.prefix() {
            return sort::sort_tokens(list, &self.design, dedupe, Some(prefix));
        }
        let mut cache = NodeCache::default();
        let parse = parse_tailwind_with_options(list, &mut cache, self.design.parser_options());
        if parse.has_errors() {
            return sort::sort_tokens(list, &self.design, dedupe, None);
        }
        sort::sort_candidates(&parse.tree(), &self.design, dedupe)
    }

    /// Whether Tailwind generates a rule for `class` in this design system.
    /// Used by the opt-in Rust conflict merger to avoid touching unknown or
    /// project-local classes.
    pub fn is_known(&self, class: &str) -> bool {
        !self.sort_candidates(class, false).had_unknown
    }

    /// The effective `@theme` value of a variable, such as `0.5rem` for
    /// `--spacing`. Falls back to the built-in theme, so this answers the value
    /// a class would compile with.
    pub fn theme_value(&self, name: &str) -> Option<&str> {
        if self.theme_variables_unprovable {
            return None;
        }
        self.design.theme_value(name)
    }

    /// Whether the project stylesheet declares `@utility <root>` or
    /// `@utility <root>-*`.
    pub fn is_project_utility(&self, root: &str) -> bool {
        self.utilities_unprovable || self.design.is_project_utility(root)
    }

    /// Whether the theme set `--spacing` itself, instead of inheriting the
    /// built-in `0.25rem`.
    pub fn spacing_overridden(&self) -> bool {
        self.theme_variables_unprovable || self.design.theme_touched("--spacing")
    }

    /// The spacing scale as a plain rem factor, when it is provably one.
    ///
    /// `Some(0.5)` for `0.5rem`, `Some(0.25)` for `4px`; `None` for anything
    /// that is not a complete `Nrem`/`Npx` scalar (`calc(…)`, `var(…)`, a
    /// percentage, a missing unit, `initial`) and for every non-positive value
    /// (`0rem`, `0px`, `-0.25rem`): a spacing scale that is zero or negative is
    /// not a scale, so `Some(_)` is always strictly positive.
    ///
    /// Callers rewriting spacing must use both accessors:
    /// `spacing_overridden() == false` ⇒ built-in `0.25rem`, rewriting allowed;
    /// overridden with `Some(scale)` ⇒ use `scale`; overridden with `None` ⇒
    /// leave spacing alone.
    pub fn spacing_scale(&self) -> Option<f64> {
        if self.theme_variables_unprovable {
            return None;
        }
        parse_spacing_scale(self.design.theme_value("--spacing")?)
    }

    /// Canonicalize a whitespace-separated Tailwind class list with the default
    /// options.
    pub fn canonicalize_list(&self, list: &str) -> String {
        self.canonicalize_list_with(list, &crate::canonicalize::Options::default())
    }

    /// Canonicalize with explicit options instead of `Options::default()`.
    ///
    /// Prefix projects only rewrite tokens carrying the project prefix;
    /// unprefixed tokens stay unchanged because they are unknown there.
    pub fn canonicalize_list_with(
        &self,
        list: &str,
        options: &crate::canonicalize::Options,
    ) -> String {
        match self.design.prefix_style() {
            None => crate::canonicalize::canonicalize_list(list, options),
            Some((PrefixStyle::Separator, prefix)) => {
                crate::canonicalize::canonicalize_list_prefixed(list, options, prefix)
            }
            Some((PrefixStyle::Concatenated, _)) => {
                let prefix = self.design.concatenated_prefix();
                canonicalize_list_concatenated(list, options, prefix.as_deref().unwrap_or_default())
            }
        }
    }
}

/// The rem factor of a `--spacing` value, or `None` when it is not a plain,
/// strictly positive `Nrem`/`Npx` scalar.
///
/// CSS comments are not part of the value, whether they trail it
/// (`0.25rem /* base */`) or lead it (`/* base */ 0.25rem`), so they are
/// stripped before parsing. Only the comments go: `0.5 rem` stays invalid.
fn parse_spacing_scale(value: &str) -> Option<f64> {
    let value = design_system::strip_css_comments(value);
    let value = value.trim();
    let split = value
        .find(|character: char| {
            !(character.is_ascii_digit() || matches!(character, '.' | '-' | '+'))
        })
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    if unit.is_empty() || !is_css_number(number) {
        return None;
    }
    let number: f64 = number.parse().ok()?;
    if !number.is_finite() || number <= 0.0 {
        return None;
    }
    match unit.to_ascii_lowercase().as_str() {
        "rem" => Some(number),
        "px" => Some(number / 16.0),
        _ => None,
    }
}

/// Whether `number` is a complete CSS number: an optional sign, then digits with
/// an optional fractional part that must itself carry a digit.
///
/// `f64::from_str` is looser than the CSS grammar and accepts `0.`, so a
/// `--spacing` value spelled `0.rem` has to be rejected here instead of being
/// read as `0.0`.
fn is_css_number(number: &str) -> bool {
    let digits = number
        .strip_prefix('+')
        .or_else(|| number.strip_prefix('-'))
        .unwrap_or(number);
    let (whole, fraction) = match digits.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (digits, None),
    };
    if !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    match fraction {
        Some(fraction) => {
            !fraction.is_empty() && fraction.bytes().all(|byte| byte.is_ascii_digit())
        }
        // `+`, `-` and the empty string have no digits at all.
        None => !whole.is_empty(),
    }
}

/// Canonicalize a class list from a v3 prefix project, where the prefix is
/// concatenated with the utility name: `tw-` + `p-[16px]` = `tw-p-[16px]`.
///
/// The variants and a leading negative sign stay outside the prefix, matching
/// v3 (`hover:tw-flex`, `-tw-mt-2`). Tokens without the prefix are unknown in
/// that project and stay byte-for-byte unchanged.
fn canonicalize_list_concatenated(
    list: &str,
    options: &crate::canonicalize::Options,
    prefix: &str,
) -> String {
    let prefix = prefix.trim_end_matches(':');
    if prefix.is_empty() {
        return crate::canonicalize::canonicalize_list(list, options);
    }
    let mut output = String::with_capacity(list.len());
    for (index, token) in crate::sorter::split_classes(list).into_iter().enumerate() {
        if index > 0 {
            output.push(' ');
        }
        output.push_str(&canonicalize_token_concatenated(token, options, prefix));
    }
    output
}

fn canonicalize_token_concatenated(
    token: &str,
    options: &crate::canonicalize::Options,
    prefix: &str,
) -> String {
    // Variants keep their position; v3 applies the prefix to the utility name.
    let variant_end = token
        .rfind(':')
        .filter(|index| !inside_brackets(token, *index))
        .map(|index| index + 1)
        .unwrap_or(0);
    let (head, core) = token.split_at(variant_end);
    let (bang, core) = match core.strip_prefix('!') {
        Some(rest) => ("!", rest),
        None => ("", core),
    };
    let (sign, core) = match core.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", core),
    };
    let Some(rest) = core.strip_prefix(prefix).filter(|rest| !rest.is_empty()) else {
        return token.to_owned();
    };
    let canonical = crate::canonicalize::canonicalize_list(rest, options);
    format!("{head}{bang}{sign}{prefix}{canonical}")
}

fn inside_brackets(text: &str, index: usize) -> bool {
    let mut depth = 0isize;
    for (offset, byte) in text.bytes().enumerate() {
        match byte {
            b'[' | b'(' => depth += 1,
            b']' | b')' => depth -= 1,
            _ => {}
        }
        if offset == index {
            return depth != 0;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sort(input: &str) -> String {
        NativeEngine::default_v4().sort_list(input, true)
    }

    fn sort_v3(input: &str) -> String {
        NativeEngine::v3().sort_list(input, true)
    }

    #[test]
    fn default_v4_uses_tailwind_css_order() {
        // Expected orders from prettier-plugin-tailwindcss with Tailwind 4.3.3.
        assert_eq!(sort("p-4 m-2 flex"), "m-2 flex p-4");
        assert_eq!(
            sort("text-red-500 bg-blue-500 border border-red-500"),
            "border border-red-500 bg-blue-500 text-red-500"
        );
        assert_eq!(
            sort("flex grid block inline-block"),
            "block flex grid inline-block"
        );
        assert_eq!(sort("-m-4 m-2 p-2 mt-1"), "-m-4 m-2 mt-1 p-2");
    }

    #[test]
    fn variants_sort_after_plain_utilities_and_by_breakpoint() {
        assert_eq!(sort("md:flex hover:flex flex"), "flex hover:flex md:flex");
        assert_eq!(sort("lg:p-4 md:p-4 sm:p-4"), "sm:p-4 md:p-4 lg:p-4");
        assert_eq!(
            sort("hover:md:flex md:hover:flex"),
            "hover:md:flex md:hover:flex"
        );
    }

    #[test]
    fn arbitrary_values_and_important_keep_tailwind_order() {
        assert_eq!(sort("w-[10px] w-4 p-[3px] p-2"), "w-4 w-[10px] p-2 p-[3px]");
        assert_eq!(sort("p-4! p-4 !p-4"), "!p-4 p-4 p-4!");
        assert_eq!(sort("p-4 p-4! p-4"), "p-4 p-4!");
    }

    #[test]
    fn dedupes_known_classes_and_preserves_unknown_ones() {
        assert_eq!(sort("custom p-4 custom p-4 zzz"), "custom custom zzz p-4");
        assert_eq!(
            NativeEngine::default_v4().sort_list("custom p-4 custom p-4", false),
            "custom custom p-4 p-4"
        );
    }

    #[test]
    fn spread_markers_stay_last() {
        assert_eq!(sort("... p-4 m-2"), "m-2 p-4 ...");
        assert_eq!(sort("… p-4 m-2 ..."), "m-2 p-4 … ...");
    }

    #[test]
    fn empty_and_unknown_lists_round_trip() {
        let engine = NativeEngine::default_v4();
        assert_eq!(engine.sort_list("", true), "");
        assert_eq!(
            engine.sort_list("zeta alpha custom", true),
            "zeta alpha custom"
        );
    }

    #[test]
    fn engine_origin_distinguishes_builtin_and_project_designs() {
        let builtin = NativeEngine::default_v4();
        assert!(builtin.is_builtin());
        assert_eq!(builtin.origin(), EngineOrigin::Builtin);
        assert_eq!(builtin.options().version, None);

        let project = NativeEngine::from_theme(
            &crate::project::ThemeModel::default(),
            EngineOptions::default(),
        )
        .expect("empty project theme");
        assert!(!project.is_builtin());
        assert_eq!(project.origin(), EngineOrigin::Project);
        assert_eq!(project.options().version, None);

        // v3 is never "builtin": a `tailwind.config.js` can still change it.
        let v3 = NativeEngine::v3();
        assert!(!v3.is_builtin());
        assert_eq!(v3.origin(), EngineOrigin::ProjectPartial);
        assert_eq!(v3.options().version, Some(3));

        // A v3 project theme keeps the partial origin.
        let v3_project = NativeEngine::from_theme(
            &crate::project::ThemeModel {
                version: Some(3),
                ..crate::project::ThemeModel::default()
            },
            EngineOptions::default(),
        )
        .expect("v3 project theme");
        assert_eq!(v3_project.origin(), EngineOrigin::ProjectPartial);
        assert_eq!(v3_project.options().version, Some(3));

        // An explicit option wins over a v4 theme.
        let forced = NativeEngine::from_theme(
            &crate::project::ThemeModel::default(),
            EngineOptions {
                version: Some(3),
                ..EngineOptions::default()
            },
        )
        .expect("forced v3 project theme");
        assert_eq!(forced.origin(), EngineOrigin::ProjectPartial);

        let partial = NativeEngine::from_theme(
            &crate::project::ThemeModel::default(),
            EngineOptions::default(),
        )
        .expect("empty project theme")
        .mark_partial();
        assert_eq!(partial.origin(), EngineOrigin::ProjectPartial);
    }

    #[test]
    fn sort_candidates_reports_known_and_unknown_candidates() {
        let outcome = NativeEngine::default_v4().sort_candidates("custom p-4 ... flex", true);
        assert!(outcome.had_unknown);
        assert_eq!(
            outcome
                .classes
                .iter()
                .map(|class| (class.text.as_str(), class.known))
                .collect::<Vec<_>>(),
            vec![
                ("custom", false),
                ("flex", true),
                ("p-4", true),
                ("...", true)
            ]
        );

        let known = NativeEngine::default_v4().sort_candidates("p-4 m-2 flex", true);
        assert!(!known.had_unknown);
        assert_eq!(known.join(), "m-2 flex p-4");
    }

    /// The v4 prefix form is `tw:` and lives in front of the variants.
    #[test]
    fn v4_prefix_stays_separator_style() {
        let engine = NativeEngine::from_theme(
            &crate::project::ThemeModel {
                prefix: Some("tw".to_owned()),
                ..crate::project::ThemeModel::default()
            },
            EngineOptions::default(),
        )
        .expect("prefixed theme");
        assert_eq!(
            engine.design().prefix_style(),
            Some((PrefixStyle::Separator, "tw"))
        );
        assert_eq!(engine.sort_list("tw:p-4 tw:flex", true), "tw:flex tw:p-4");
        // v4 orders by property signature: `m` before `mt`, and `!p-4` last.
        assert_eq!(
            engine.sort_list("tw:-mt-2 tw:m-2 tw:!p-4", true),
            "tw:m-2 tw:-mt-2 tw:!p-4"
        );
        assert_eq!(
            engine.sort_list("tw:hover:flex tw:flex", true),
            "tw:flex tw:hover:flex"
        );
        assert!(engine.is_known("tw:p-4"));
        // The v3 spelling is unknown in a v4 prefix project.
        assert!(!engine.is_known("tw-p-4"));
    }

    /// The v3 prefix form is string concatenation on the utility name.
    #[test]
    fn v3_prefix_is_concatenated_after_variants() {
        let engine = NativeEngine::from_theme(
            &crate::project::ThemeModel::default(),
            EngineOptions {
                prefix: Some("tw-".to_owned()),
                important: false,
                version: Some(3),
            },
        )
        .expect("v3 prefixed theme");
        assert_eq!(
            engine.design().prefix_style(),
            Some((PrefixStyle::Concatenated, "tw-"))
        );
        assert_eq!(engine.sort_list("tw-p-4 tw-flex", true), "tw-flex tw-p-4");
        assert_eq!(
            engine.sort_list("tw-mt-2 -tw-mt-4 tw-p-4", true),
            "-tw-mt-4 tw-mt-2 tw-p-4"
        );
        assert_eq!(
            engine.sort_list("hover:tw-flex tw-flex", true),
            "tw-flex hover:tw-flex"
        );
        assert!(engine.is_known("tw-p-4"));
        assert!(engine.is_known("tw-bg-red-500/50"));
        // The v4 spelling is unknown in a v3 prefix project.
        assert!(!engine.is_known("tw:p-4"));
    }

    #[test]
    fn canonicalize_prefix_forms() {
        let v4 = NativeEngine::from_theme(
            &crate::project::ThemeModel {
                prefix: Some("tw".to_owned()),
                ..crate::project::ThemeModel::default()
            },
            EngineOptions::default(),
        )
        .expect("v4 prefixed theme");
        assert_eq!(v4.canonicalize_list("tw:mt-[16px]"), "tw:mt-4");

        let v3 = NativeEngine::from_theme(
            &crate::project::ThemeModel::default(),
            EngineOptions {
                prefix: Some("tw-".to_owned()),
                important: false,
                version: Some(3),
            },
        )
        .expect("v3 prefixed theme");
        assert_eq!(v3.canonicalize_list("tw-mt-[16px]"), "tw-mt-4");
        assert_eq!(v3.canonicalize_list("-tw-mt-[16px]"), "-tw-mt-4");
        assert_eq!(v3.canonicalize_list("hover:tw-mt-[16px]"), "hover:tw-mt-4");
        // Unprefixed tokens are unknown in a prefix project.
        assert_eq!(v3.canonicalize_list("mt-[16px]"), "mt-[16px]");
    }

    #[test]
    fn v3_only_classes_are_recognized_only_in_v3_mode() {
        for class in ["bg-opacity-50", "text-opacity-75", "order-first", "blur-0"] {
            assert!(NativeEngine::v3().is_known(class), "{class}");
        }
        // `bg-opacity-*` does not exist in v4 at all.
        assert!(!NativeEngine::default_v4().is_known("bg-opacity-50"));
        assert!(NativeEngine::default_v4().is_known("opacity-50"));
        assert_eq!(
            sort_v3("opacity-50 bg-opacity-50"),
            "bg-opacity-50 opacity-50"
        );
        // The six `*-opacity-*` plugins are v3-only.
        assert!(!NativeEngine::default_v4().is_known("divide-opacity-50"));
        assert!(NativeEngine::default_v4().is_known("divide-red-500"));
        assert_eq!(sort_v3("order-2 order-none"), "order-2 order-none");
    }

    #[test]
    fn design_system_exposes_effective_theme_values_and_project_utilities() {
        // Both built-in versions answer the base spacing variable.
        assert_eq!(
            NativeEngine::default_v4().design().theme_value("--spacing"),
            Some("0.25rem")
        );
        assert_eq!(
            NativeEngine::v3().design().theme_value("--spacing"),
            Some("0.25rem")
        );
        assert_eq!(
            NativeEngine::v3().design().theme_value("--color-brand-500"),
            None
        );

        let theme = crate::project::ThemeModel {
            theme: vec![
                crate::project::ThemeVariable {
                    name: "--spacing".to_owned(),
                    value: "0.3rem".to_owned(),
                    options: Vec::new(),
                },
                crate::project::ThemeVariable {
                    name: "--color-brand-500".to_owned(),
                    value: "#00f".to_owned(),
                    options: Vec::new(),
                },
            ],
            utilities: vec![crate::project::UtilityDefinition {
                name: "content-auto".to_owned(),
                declarations: vec![("content-visibility".to_owned(), "auto".to_owned())],
                body: "content-visibility: auto;".to_owned(),
            }],
            ..crate::project::ThemeModel::default()
        };
        let engine =
            NativeEngine::from_theme(&theme, EngineOptions::default()).expect("project theme");
        assert_eq!(engine.design().theme_value("--spacing"), Some("0.3rem"));
        assert_eq!(
            engine.design().theme_value("--color-brand-500"),
            Some("#00f")
        );
        assert!(engine.design().is_project_utility("content-auto"));
        assert!(!engine.design().is_project_utility("content"));
        // `initial` removes the effective value again.
        let mut removed = theme.clone();
        removed.theme = vec![crate::project::ThemeVariable {
            name: "--spacing".to_owned(),
            value: "initial".to_owned(),
            options: Vec::new(),
        }];
        let engine =
            NativeEngine::from_theme(&removed, EngineOptions::default()).expect("reset theme");
        assert_eq!(engine.design().theme_value("--spacing"), None);
    }

    #[test]
    fn spacing_scale_reads_the_theme_and_refuses_derived_values() {
        // Built-in: not overridden, provably 0.25rem.
        let v4 = NativeEngine::default_v4();
        assert!(!v4.spacing_overridden());
        assert_eq!(v4.spacing_scale(), Some(0.25));

        let theme = |value: &str| crate::project::ThemeModel {
            theme: vec![crate::project::ThemeVariable {
                name: "--spacing".to_owned(),
                value: value.to_owned(),
                options: Vec::new(),
            }],
            ..crate::project::ThemeModel::default()
        };

        let half =
            NativeEngine::from_theme(&theme("0.5rem"), EngineOptions::default()).expect("theme");
        assert!(half.spacing_overridden());
        assert_eq!(half.theme_value("--spacing"), Some("0.5rem"));
        assert_eq!(half.spacing_scale(), Some(0.5));

        // A bare `--spacing` is not a namespaced key, so this also guards that
        // `theme_value` sees namespace-less variables.
        let pixels =
            NativeEngine::from_theme(&theme("4px"), EngineOptions::default()).expect("theme");
        assert!(pixels.spacing_overridden());
        assert_eq!(pixels.spacing_scale(), Some(0.25));

        // A CSS comment is not part of the value, so it can't disable the
        // spacing rewrite.
        let commented =
            NativeEngine::from_theme(&theme("0.25rem /* base */"), EngineOptions::default())
                .expect("commented theme");
        assert!(commented.spacing_overridden());
        assert_eq!(commented.spacing_scale(), Some(0.25));

        for derived in [
            "calc(0.25rem * 2)",
            "var(--my-spacing)",
            "0.5",
            "50%",
            "0.5em",
            "initial",
            // Not a scale: `Some(_)` would be a division trap and would
            // contradict `spacing_overridden() == true`.
            "0rem",
            "0px",
            "0.rem",
            "-0.25rem",
            "-1px",
        ] {
            let engine =
                NativeEngine::from_theme(&theme(derived), EngineOptions::default()).expect("theme");
            assert!(
                engine.spacing_overridden(),
                "{derived} must count as overridden"
            );
            assert_eq!(
                engine.spacing_scale(),
                None,
                "{derived} must not be provable"
            );
        }
    }

    /// A `--spacing` literal is provable only when it is a complete CSS number
    /// with a `rem`/`px` unit and a strictly positive value. `0.` is not a CSS
    /// number, so it must not be read as `0.0`, and `Some(_)` is never `<= 0`:
    /// `spacing_overridden() == true` with `spacing_scale() == Some(0.0)` would
    /// be a contradictory pair and a division trap for the next caller. The
    /// signs and the ASCII case of the unit follow CSS, which accepts both.
    #[test]
    fn spacing_scale_literal_table() {
        let cases: [(&str, Option<f64>); 40] = [
            // Complete, strictly positive CSS numbers in a `rem`/`px` unit.
            ("0.25rem", Some(0.25)),
            ("0.5rem", Some(0.5)),
            ("1rem", Some(1.0)),
            ("1REM", Some(1.0)),
            ("+0.5rem", Some(0.5)),
            (".5rem", Some(0.5)),
            ("4px", Some(0.25)),
            ("1px", Some(0.0625)),
            ("+16PX", Some(1.0)),
            (" 0.5rem ", Some(0.5)),
            // A CSS comment is not part of the value, whether it trails,
            // leads, or sits between the number and its unit.
            ("0.25rem /* base */", Some(0.25)),
            ("0.25rem/*base*/", Some(0.25)),
            ("/* x */ 0.25rem", Some(0.25)),
            ("/*x*/0.25rem/*y*/", Some(0.25)),
            ("0.25/*x*/rem", Some(0.25)),
            ("/* x */", None),
            // A fractional part without digits is not a CSS number.
            ("0.rem", None),
            ("0.px", None),
            ("1.", None),
            ("1.rem", None),
            (".rem", None),
            ("..5rem", None),
            ("1.2.3rem", None),
            // A zero or negative value is not a spacing scale.
            ("0rem", None),
            ("0px", None),
            ("0.0rem", None),
            ("-0.25rem", None),
            ("-1px", None),
            ("-0.5rem", None),
            // No digits, no unit, or a non-scalar value.
            ("+", None),
            ("-", None),
            ("rem", None),
            ("0.5", None),
            ("50%", None),
            ("0.5em", None),
            ("1rem /*c*/", Some(1.0)),
            ("0.5 rem", None),
            ("", None),
            ("calc(0.25rem * 2)", None),
            ("var(--my-spacing)", None),
        ];
        for (value, expected) in cases {
            assert_eq!(parse_spacing_scale(value), expected, "{value:?}");
        }
    }

    #[test]
    fn unprovable_theme_disables_every_theme_derived_answer() {
        let bare = NativeEngine::default_v4();
        assert!(!bare.theme_unprovable());
        assert!(!bare.spacing_overridden());
        assert_eq!(bare.spacing_scale(), Some(0.25));
        assert!(!bare.is_project_utility("p"));

        // `tailwind_order = rust` with a project theme: the design is stripped,
        // so every theme answer must be conservative without changing the
        // origin or the built-in classification.
        let stripped = NativeEngine::default_v4().mark_theme_unprovable();
        assert!(stripped.theme_unprovable());
        assert!(stripped.spacing_overridden());
        assert_eq!(stripped.spacing_scale(), None);
        assert!(stripped.is_project_utility("p"));
        assert!(stripped.is_project_utility("anything-at-all"));
        assert_eq!(stripped.theme_value("--spacing"), None);
        assert_eq!(stripped.origin(), EngineOrigin::Builtin);
        assert!(stripped.is_builtin());

        // Only the theme answers change: the order is the same one the
        // unstripped engine produces, class for class.
        let list = "custom p-4 ... mt-[3px] -m-2 flex";
        let ordered = |engine: &NativeEngine| {
            engine
                .sort_candidates(list, true)
                .classes
                .into_iter()
                .map(|class| (class.text, class.known))
                .collect::<Vec<_>>()
        };
        assert_eq!(ordered(&stripped), ordered(&bare));
        assert_eq!(stripped.sort_list(list, true), bare.sort_list(list, true));

        // v3 as well; the options and the order stay those of v3.
        let v3 = NativeEngine::v3().mark_theme_unprovable();
        assert!(v3.spacing_overridden());
        assert_eq!(v3.spacing_scale(), None);
        assert_eq!(v3.options().version, Some(3));
        assert_eq!(v3.sort_list("p-2 p-10", true), "p-10 p-2");
        assert_eq!(v3.origin(), EngineOrigin::ProjectPartial);

        // Combining both markers keeps both effects.
        let combined = NativeEngine::default_v4()
            .mark_theme_unprovable()
            .mark_partial();
        assert_eq!(combined.origin(), EngineOrigin::ProjectPartial);
        assert_eq!(combined.spacing_scale(), None);
    }

    /// The two halves of "theme unprovable" are independent facts: dropping the
    /// variables must not pretend every root is a project `@utility`, and
    /// dropping the utilities must not disable the built-in spacing scale. This
    /// is the difference a colour-only theme needs: it cannot define
    /// `@utility p-*`, so a collapse must stay allowed there.
    #[test]
    fn theme_variable_and_utility_markers_are_independent() {
        let colour_only = crate::project::ThemeModel {
            theme: vec![crate::project::ThemeVariable {
                name: "--color-brand".to_owned(),
                value: "red".to_owned(),
                options: Vec::new(),
            }],
            ..crate::project::ThemeModel::default()
        };
        let exact = NativeEngine::from_theme(&colour_only, EngineOptions::default())
            .expect("colour-only theme");
        // Neither marker: both answers are exact.
        assert!(!exact.is_project_utility("p"));
        assert!(!exact.spacing_overridden());
        assert_eq!(exact.spacing_scale(), Some(0.25));
        assert_eq!(exact.theme_value("--color-brand"), Some("red"));

        // Variables dropped, utilities kept: values become conservative, the
        // absence of `@utility p-*` is still provable.
        let variables = NativeEngine::from_theme(&colour_only, EngineOptions::default())
            .expect("colour-only theme")
            .mark_theme_variables_unprovable();
        assert!(!variables.is_project_utility("p"));
        assert!(variables.spacing_overridden());
        assert_eq!(variables.spacing_scale(), None);
        assert_eq!(variables.theme_value("--color-brand"), None);

        // Utilities dropped, variables kept: every root may be an `@utility`,
        // the built-in spacing scale stays exact.
        let utilities = NativeEngine::default_v4().mark_utilities_unprovable();
        assert!(utilities.is_project_utility("p"));
        assert!(utilities.is_project_utility("anything-at-all"));
        assert!(!utilities.spacing_overridden());
        assert_eq!(utilities.spacing_scale(), Some(0.25));
        assert_eq!(utilities.theme_value("--spacing"), Some("0.25rem"));

        // Both markers: both answers conservative.
        let both = NativeEngine::default_v4()
            .mark_theme_variables_unprovable()
            .mark_utilities_unprovable();
        assert!(both.theme_unprovable());
        assert!(both.is_project_utility("p"));
        assert_eq!(both.spacing_scale(), None);
        assert_eq!(both.theme_value("--spacing"), None);

        // Neither marker changes the order, and neither marker changes it when
        // compared with the same design system without that marker.
        let list = "custom p-4 ... mt-[3px] -m-2 flex";
        let ordered = |engine: &NativeEngine| {
            engine
                .sort_candidates(list, true)
                .classes
                .into_iter()
                .map(|class| (class.text, class.known))
                .collect::<Vec<_>>()
        };
        assert_eq!(ordered(&variables), ordered(&exact));
        assert_eq!(ordered(&utilities), ordered(&NativeEngine::default_v4()));
        assert_eq!(ordered(&both), ordered(&NativeEngine::default_v4()));
    }

    #[test]
    fn v3_order_is_ascii_within_a_plugin() {
        assert_eq!(sort_v3("p-2 p-10"), "p-10 p-2");
        assert_eq!(sort_v3("inset-2 inset-10"), "inset-10 inset-2");
        assert_eq!(
            sort_v3("block inline-block flex inline-flex grid hidden"),
            "block inline-block flex inline-flex grid hidden"
        );
    }
}
