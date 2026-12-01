//! Native, dependency-free Tailwind CSS ordering and canonicalization.
//!
//! This module is the no-Node execution path. The implementation is ported from
//! Biome's Tailwind v4 engine (MIT/Apache-2.0). The public surface is the
//! contract every other layer builds against.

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
mod sort;
mod sort_variants;
mod variants;

pub(crate) use candidate::{CandidatePlacement, Signature};
pub use candidate_properties::CandidateProperties;
pub use design_system::TailwindDesignSystem;
pub use preset::THEME_COLOR_VALUES;
pub use sort::{SortOutcome, SortedClass};
pub(crate) use variants::VariantKey;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineOptions {
    pub prefix: Option<String>,
    pub important: bool,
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
}

#[derive(Clone, Debug)]
pub struct NativeEngine {
    design: Arc<TailwindDesignSystem>,
    options: EngineOptions,
    origin: EngineOrigin,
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
        }
    }

    /// Build the design system from a project stylesheet model.
    pub fn from_theme(theme: &ThemeModel, options: EngineOptions) -> Result<Self, EngineError> {
        let mut design = TailwindDesignSystem::from_theme(theme)?;
        if options.prefix.is_some() {
            design.set_prefix(options.prefix.clone());
        }
        if options.important {
            design.set_important(true);
        }
        Ok(Self {
            design: Arc::new(design),
            options,
            origin: EngineOrigin::Project,
        })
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

    /// Sort a whitespace-separated Tailwind class list.
    ///
    /// Known classes are placed in Tailwind v4's generated CSS order. Unknown
    /// classes keep their input order ahead of them, the spread markers `...`
    /// and `…` stay last, and duplicates are removed only for known candidates.
    pub fn sort_list(&self, list: &str, dedupe: bool) -> String {
        self.sort_candidates(list, dedupe).join()
    }

    /// Sort a class list and return per-candidate details.
    ///
    /// `had_unknown` lets the sorter apply the conservative fallback without
    /// parsing the list twice.
    pub fn sort_candidates(&self, list: &str, dedupe: bool) -> SortOutcome {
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

    /// Canonicalize a whitespace-separated Tailwind class list.
    ///
    /// Prefix projects only rewrite tokens carrying the project prefix;
    /// unprefixed tokens stay unchanged because they are unknown there.
    pub fn canonicalize_list(&self, list: &str) -> String {
        let options = crate::canonicalize::Options::default();
        match self.design.prefix() {
            Some(prefix) => crate::canonicalize::canonicalize_list_prefixed(list, &options, prefix),
            None => crate::canonicalize::canonicalize_list(list, &options),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sort(input: &str) -> String {
        NativeEngine::default_v4().sort_list(input, true)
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

        let project = NativeEngine::from_theme(
            &crate::project::ThemeModel::default(),
            EngineOptions::default(),
        )
        .expect("empty project theme");
        assert!(!project.is_builtin());
        assert_eq!(project.origin(), EngineOrigin::Project);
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
}
