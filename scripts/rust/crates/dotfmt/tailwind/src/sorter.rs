use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use rustywind_core::pattern_sorter::PatternSorter;

use crate::config::{Config, OrderSource};
use crate::engine::{EngineOrigin, NativeEngine};
use crate::order::OrderTable;

static RUST_FALLBACK: LazyLock<PatternSorter> = LazyLock::new(PatternSorter::new);

pub fn split_classes(list: &str) -> Vec<&str> {
    let mut classes = Vec::new();
    let mut start = None;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (offset, character) in list.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            start.get_or_insert(offset);
            continue;
        }
        if let Some(current) = quote {
            if character == current {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' => {
                start.get_or_insert(offset);
                quote = Some(character);
            }
            '[' | '(' | '{' => {
                start.get_or_insert(offset);
                depth += 1;
            }
            ']' | ')' | '}' => {
                start.get_or_insert(offset);
                depth = depth.saturating_sub(1);
            }
            _ if character.is_whitespace() && depth == 0 => {
                if let Some(start) = start.take() {
                    classes.push(&list[start..offset]);
                }
            }
            _ => {
                start.get_or_insert(offset);
            }
        }
    }
    if let Some(start) = start {
        classes.push(&list[start..]);
    }
    classes
}

pub fn sort_class_list(list: &str, table: &OrderTable, dedupe: bool) -> String {
    sort_tokens(&split_classes(list), table, dedupe)
}

/// A class list split into tokens and the exact whitespace between them.
///
/// Whitespace inside brackets, quotes, or escaped sequences stays part of the
/// token, matching [`split_classes`]. `separators[i]` follows `classes[i]`;
/// `leading` and `trailing` are the runs before the first and after the last
/// token.
struct TokenParts<'a> {
    leading: &'a str,
    classes: Vec<&'a str>,
    separators: Vec<&'a str>,
    trailing: &'a str,
}

fn split_token_parts(list: &str) -> TokenParts<'_> {
    let mut parts = TokenParts {
        leading: "",
        classes: Vec::new(),
        separators: Vec::new(),
        trailing: "",
    };
    let mut start: Option<usize> = None;
    let mut whitespace_start: Option<usize> = None;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;

    for (offset, character) in list.char_indices() {
        if escaped {
            escaped = false;
            start.get_or_insert(offset);
            continue;
        }
        if character == '\\' {
            escaped = true;
            start.get_or_insert(offset);
            continue;
        }
        if let Some(current) = quote {
            if character == current {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' => {
                start.get_or_insert(offset);
                quote = Some(character);
            }
            '[' | '(' | '{' => {
                start.get_or_insert(offset);
                depth += 1;
            }
            ']' | ')' | '}' => {
                start.get_or_insert(offset);
                depth = depth.saturating_sub(1);
            }
            _ if character.is_whitespace() && depth == 0 => {
                if let Some(start) = start.take() {
                    parts.classes.push(&list[start..offset]);
                    whitespace_start = Some(offset);
                } else if whitespace_start.is_none() {
                    whitespace_start = Some(offset);
                }
            }
            _ => {
                if let Some(whitespace_start) = whitespace_start.take() {
                    let whitespace = &list[whitespace_start..offset];
                    if parts.classes.is_empty() {
                        parts.leading = whitespace;
                    } else {
                        parts.separators.push(whitespace);
                    }
                }
                start.get_or_insert(offset);
            }
        }
    }

    if let Some(start) = start {
        parts.classes.push(&list[start..]);
        if let Some(whitespace_start) = whitespace_start {
            parts.trailing = &list[whitespace_start..];
        }
    } else if let Some(whitespace_start) = whitespace_start {
        // Whitespace-only input (or whitespace after the last token).
        let whitespace = &list[whitespace_start..];
        if parts.classes.is_empty() {
            parts.leading = whitespace;
        } else {
            parts.trailing = whitespace;
        }
    }
    parts
}

/// Reassemble sorted classes using the original whitespace runs while keeping
/// leading/trailing runs. One separator is dropped for each duplicate removed
/// by `dedupe`, so separators stay associated with their positions instead of
/// collapsing to single spaces.
fn join_preserved(parts: &TokenParts<'_>, sorted: &[(&str, bool)], dedupe: bool) -> String {
    let mut seen = HashSet::new();
    let mut kept: Vec<&str> = Vec::with_capacity(sorted.len());
    let mut removed = Vec::new();
    for (index, (class, known)) in sorted.iter().enumerate() {
        if dedupe && *known && !seen.insert(*class) {
            removed.push(index);
            continue;
        }
        kept.push(*class);
    }

    let mut separators: Vec<Option<&str>> = parts.separators.iter().copied().map(Some).collect();
    for index in removed {
        if index > 0 && index - 1 < separators.len() {
            separators[index - 1] = None;
        }
    }
    let mut separators = separators.into_iter().flatten();

    let mut output = String::with_capacity(parts.leading.len() + parts.trailing.len());
    output.push_str(parts.leading);
    for (index, class) in kept.iter().enumerate() {
        if index > 0
            && let Some(separator) = separators.next()
        {
            output.push_str(separator);
        }
        output.push_str(class);
    }
    output.push_str(parts.trailing);
    output
}

pub(crate) fn sort_tokens(tokens: &[&str], table: &OrderTable, dedupe: bool) -> String {
    if tokens.is_empty() {
        return String::new();
    }
    if table.is_empty() {
        return sort_with_rust_fallback(tokens, dedupe);
    }
    let ordered = ordered_tokens(tokens, table);
    let mut seen = HashSet::new();
    let mut output = Vec::with_capacity(ordered.len());
    for (class, order) in ordered {
        if dedupe && order.is_some() && !seen.insert(class) {
            continue;
        }
        output.push(class);
    }
    output.join(" ")
}

fn ordered_tokens<'a>(tokens: &[&'a str], table: &OrderTable) -> Vec<(&'a str, Option<i64>)> {
    let mut ordered: Vec<(&str, Option<i64>)> = tokens
        .iter()
        .map(|class| (*class, table.order(class).flatten()))
        .collect();
    ordered.sort_by(|(a, a_order), (b, b_order)| {
        let (a_ellipsis, b_ellipsis) = (is_ellipsis(a), is_ellipsis(b));
        if a_ellipsis != b_ellipsis {
            return a_ellipsis.cmp(&b_ellipsis);
        }
        if a_ellipsis {
            return std::cmp::Ordering::Equal;
        }
        match (a_order, b_order) {
            (Some(a), Some(b)) => a.cmp(b),
            (None, Some(_)) => std::cmp::Ordering::Less,
            (Some(_), None) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });
    ordered
}

fn sort_with_rust_fallback(tokens: &[&str], dedupe: bool) -> String {
    if let Some(sorted) = rustywind_sorted(tokens) {
        return join_fallback(sorted, dedupe);
    }
    let (ascii, other): (Vec<&str>, Vec<&str>) = tokens.iter().partition(|class| class.is_ascii());
    let ascii = rustywind_sorted(&ascii).unwrap_or(ascii);
    let mut classes = ascii;
    classes.extend(other);
    join_fallback_safe(classes, dedupe)
}

fn join_fallback_safe(classes: Vec<&str>, dedupe: bool) -> String {
    if !dedupe {
        return classes.join(" ");
    }
    let mut seen = HashSet::new();
    classes
        .into_iter()
        .filter(|class| {
            let known = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                RUST_FALLBACK.get_sort_key(class).is_some()
            }))
            .unwrap_or(false);
            if known { seen.insert(*class) } else { true }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn rustywind_sorted<'a>(tokens: &[&'a str]) -> Option<Vec<&'a str>> {
    let sorted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rustywind_core::pattern_sorter::sort_classes(tokens)
    }))
    .ok()?;
    let mut before = tokens.to_vec();
    let mut after = sorted.clone();
    before.sort_unstable();
    after.sort_unstable();
    (before == after).then_some(sorted)
}

fn join_fallback(classes: Vec<&str>, dedupe: bool) -> String {
    if !dedupe {
        return classes.join(" ");
    }
    let mut seen = HashSet::new();
    classes
        .into_iter()
        .filter(|class| {
            if RUST_FALLBACK.get_sort_key(class).is_some() {
                seen.insert(*class)
            } else {
                true
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn is_known(table: &OrderTable, class: &str) -> bool {
    if table.is_empty() {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            RUST_FALLBACK.get_sort_key(class).is_some()
        }))
        .unwrap_or(false)
    } else {
        table.is_known(class)
    }
}

fn is_ellipsis(class: &str) -> bool {
    class == "..." || class == "…"
}

/// Every root [`crate::canonicalize`]'s collapse can *emit*.
///
/// Source of truth: `canonicalize::FAMILY_ROOTS` paired with
/// `Family::root(part)` (`canonicalize/mod.rs`); that table is private, so the
/// union is restated here. `canonical_family_utilities` emits `Part::All`,
/// `Part::X`, `Part::Y` for any complete group and a single physical side for a
/// duplicate-only group, which is why the per-side roots of margin, padding,
/// inset, scroll-margin and scroll-padding are included as well.
/// `gap`/`border-spacing` have no single-side form.
///
/// A root missing here silently re-opens the `@utility` hole, so
/// `every_root_collapse_can_emit_is_gated` pins the emitted set in a test.
const COLLAPSIBLE_ROOTS: &[&str] = &[
    "m",
    "mx",
    "my",
    "mt",
    "mr",
    "mb",
    "ml",
    "p",
    "px",
    "py",
    "pt",
    "pr",
    "pb",
    "pl",
    "inset",
    "inset-x",
    "inset-y",
    "top",
    "right",
    "bottom",
    "left",
    "gap",
    "gap-x",
    "gap-y",
    "border-spacing",
    "border-spacing-x",
    "border-spacing-y",
    "scroll-m",
    "scroll-mx",
    "scroll-my",
    "scroll-mt",
    "scroll-mr",
    "scroll-mb",
    "scroll-ml",
    "scroll-p",
    "scroll-px",
    "scroll-py",
    "scroll-pt",
    "scroll-pr",
    "scroll-pb",
    "scroll-pl",
];

/// Whether this engine's design system is known to be complete, that is: only
/// [`EngineOrigin::Project`]. `Builtin` never saw the project at all, and
/// `ProjectPartial` saw it only partially (skipped JavaScript config/plugins,
/// or a v3 project whose `tailwind.config.js` is never read).
fn is_complete_project(engine: &NativeEngine) -> bool {
    match engine.origin() {
        EngineOrigin::Project => true,
        EngineOrigin::Builtin | EngineOrigin::ProjectPartial => false,
    }
}

/// Where a [Sorter] gets its Tailwind order from.
#[derive(Clone, Debug)]
pub enum Backend {
    /// An explicit order table, usually produced by project discovery.
    Table(Arc<OrderTable>),
    /// The native Tailwind v4 design system.
    Native(Arc<NativeEngine>),
}

#[derive(Clone, Debug)]
pub struct Sorter {
    backend: Backend,
    config: Config,
    project_root: Option<PathBuf>,
}

impl Sorter {
    pub fn new(table: Arc<OrderTable>, config: Config) -> Self {
        Self {
            backend: Backend::Table(table),
            config,
            project_root: None,
        }
    }

    pub fn native(engine: Arc<NativeEngine>, config: Config) -> Self {
        Self {
            backend: Backend::Native(engine),
            config,
            project_root: None,
        }
    }

    /// Kept for source compatibility with the project-order path. The native
    /// backend does not need a project root.
    pub fn with_project_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.project_root = Some(root.into());
        self
    }

    pub fn backend(&self) -> &Backend {
        &self.backend
    }

    pub fn table(&self) -> Option<&OrderTable> {
        match &self.backend {
            Backend::Table(table) => Some(table),
            Backend::Native(_) => None,
        }
    }

    pub fn engine(&self) -> Option<&NativeEngine> {
        match &self.backend {
            Backend::Table(_) => None,
            Backend::Native(engine) => Some(engine),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn sort_list(&self, list: &str) -> String {
        let rewritten = self.canonicalize_before_sort(list);
        let dedupe = self.config.dedupe && !self.config.preserve_duplicates;
        match &self.backend {
            Backend::Native(engine) => self.sort_native(engine, rewritten.as_ref(), dedupe),
            Backend::Table(table) => self.sort_table(table, rewritten.as_ref(), dedupe),
        }
    }

    /// Rewrite `list` to its canonical form before sorting.
    ///
    /// Canonicalization runs when [`Config::canonicalize`] is set, and also
    /// when [`Config::collapse`] / [`Config::collapse_logical`] are: both are
    /// documented modifiers that imply it.
    ///
    /// A collapse is rejected when it invents a class the design system does
    /// not know (see [`Self::unknown_classes`]); the non-collapsed rewrite is
    /// returned instead and sorted normally by the caller.
    ///
    /// A project that redefines a collapsible root with `@utility` also turns
    /// the collapse off (see [`Self::collapse_is_blocked`]); the list is still
    /// canonicalized and sorted, just never combined.
    fn canonicalize_before_sort<'a>(&self, list: &'a str) -> Cow<'a, str> {
        let requested = self.config.collapse || self.config.collapse_logical;
        let collapsing = requested && !self.collapse_is_blocked();
        if !(self.config.canonicalize || requested) {
            return Cow::Borrowed(list);
        }
        let rewritten = self.rewrite(list, collapsing);
        if !collapsing {
            return Cow::Owned(rewritten);
        }
        let collapsed_unknown = self.unknown_classes(&rewritten);
        if collapsed_unknown.is_empty() {
            return Cow::Owned(rewritten);
        }
        // Q4: a collapse is rejected when it *invents* a class the design
        // system does not know — either the combined utility does not exist
        // here at all, or it is defined by a plugin the engine cannot see.
        //
        // The comparison is between the unknown class *sets*, not between two
        // `had_unknown` flags: a list that was already unknown carries the
        // same unknowns into both rewrites, so "was already unknown" may be
        // neither a reason to reject the collapse (that would silently stop
        // sorting every list holding one unknown class) nor a reason to accept
        // an invented class. A collapse is therefore rejected exactly when the
        // collapsed rewrite has an unknown the non-collapsed rewrite does not.
        // A list that was already unknown stays sorted, because sorting known
        // classes around a stable unknown block is the documented behaviour.
        //
        // Rejection is silent by design: no warning is emitted, the list is
        // simply sorted on the non-collapsed rewrite, which rewrites one token
        // at a time and so cannot invent a class. The caller's own unknown
        // handling then decides how that list is ordered.
        //
        // The `@utility` hole is closed separately by
        // [`Self::collapse_is_blocked`]. What is left is a `ProjectPartial`
        // design whose `@plugin`/JS config defines a functional root we cannot
        // enumerate: `is_known` catches an emitted class that does not exist,
        // but not one that exists with a plugin-provided body. Reported as a
        // residual risk.
        let plain = self.rewrite(list, false);
        let already_unknown = self.unknown_classes(&plain);
        if collapsed_unknown.is_subset(&already_unknown) {
            return Cow::Owned(rewritten);
        }
        Cow::Owned(plain)
    }

    /// Whether the project redefined a root this collapse can emit.
    ///
    /// `@utility p-*` (or `@utility p`) can make `p-6` mean something other
    /// than "padding 6 on all four sides", so combining `px-6 py-6` into
    /// `p-6` would change declarations. [`COLLAPSIBLE_ROOTS`] is the closed set
    /// of roots the collapse can produce, so asking about exactly those keeps
    /// an unrelated `@utility content-auto` from disabling the pass.
    ///
    /// The table backend has no stylesheet, so nothing can be redefined there.
    fn collapse_is_blocked(&self) -> bool {
        match &self.backend {
            Backend::Native(engine) => COLLAPSIBLE_ROOTS
                .iter()
                .any(|root| engine.is_project_utility(root)),
            Backend::Table(_) => false,
        }
    }

    /// Canonicalize `list`, combining families only when `collapse` is set.
    fn rewrite(&self, list: &str, collapse: bool) -> String {
        let options = self.canonicalize_options(collapse);
        match &self.backend {
            Backend::Native(engine) => engine.canonicalize_list_with(list, &options),
            Backend::Table(_) => crate::canonicalize::canonicalize_list(list, &options),
        }
    }

    /// The canonicalize options this backend can prove.
    fn canonicalize_options(&self, collapse: bool) -> crate::canonicalize::Options {
        let mut options = crate::canonicalize::Options {
            collapse: collapse && self.config.collapse,
            logical_to_physical: collapse && self.config.collapse_logical,
            ..crate::canonicalize::Options::default()
        };
        match &self.backend {
            Backend::Native(engine) => {
                // M5: never rewrite an arbitrary length to a spacing step
                // unless the theme's spacing scale is provable.
                // `Options::default()` already carries the built-in `0.25rem`,
                // so an untouched `--spacing` needs no adjustment.
                match (engine.spacing_overridden(), engine.spacing_scale()) {
                    (false, _) => {}
                    (true, Some(rem)) => options.spacing_rem = rem,
                    (true, None) => options.spacing_rewrite = false,
                }
            }
            Backend::Table(_) => {
                // This backend has no theme at all: it is the CSS `@apply`
                // order table and the sorter's test harness. It cannot prove a
                // spacing scale, so it must never turn `p-[3px]` into
                // `p-0.75`.
                options.spacing_rewrite = false;
            }
        }
        options
    }

    /// Every class in `list` this backend's design system does not know.
    ///
    /// One extra engine parse per class list; only a collapsing pass pays for
    /// it. Spread markers are not counted, matching `SortOutcome::had_unknown`.
    fn unknown_classes(&self, list: &str) -> BTreeSet<String> {
        match &self.backend {
            Backend::Native(engine) => engine
                .sort_candidates(list, false)
                .classes
                .into_iter()
                .filter(|class| !class.known)
                .map(|class| class.text)
                .collect(),
            Backend::Table(table) => split_classes(list)
                .into_iter()
                .filter(|class| !is_ellipsis(class) && !is_known(table, class))
                .map(str::to_owned)
                .collect(),
        }
    }

    fn sort_native(&self, engine: &NativeEngine, list: &str, dedupe: bool) -> String {
        // `merge` rewrites the token list (dropping the tokens it resolves), so
        // it cannot honour per-separator whitespace positions; `merge` and
        // `preserve_whitespace` are therefore mutually exclusive and merge is
        // skipped when whitespace is preserved.
        if self.config.merge && !self.config.preserve_whitespace {
            let tokens = split_classes(list);
            if tokens.len() > 1 {
                let merged = crate::merge::merge_tokens(&tokens, engine, dedupe);
                let merged_list = merged.join(" ");
                let outcome = engine.sort_candidates(&merged_list, dedupe);
                if self.conservative_fallback(engine, outcome.had_unknown) {
                    return list.to_owned();
                }
                return outcome.join();
            }
        }
        if self.config.preserve_whitespace {
            let parts = split_token_parts(list);
            if parts.classes.is_empty() {
                return list.to_owned();
            }
            let joined = parts.classes.join(" ");
            let outcome = engine.sort_candidates(&joined, false);
            if self.conservative_fallback(engine, outcome.had_unknown) {
                return list.to_owned();
            }
            if outcome.classes.len() != parts.classes.len() {
                // The parser saw a different token count; fall back to the
                // normal joined path rather than pairing classes incorrectly.
                let outcome = engine.sort_candidates(list, dedupe);
                if self.conservative_fallback(engine, outcome.had_unknown) {
                    return list.to_owned();
                }
                return outcome.join();
            }
            let sorted: Vec<(&str, bool)> = outcome
                .classes
                .iter()
                .map(|class| (class.text.as_str(), class.known))
                .collect();
            return join_preserved(&parts, &sorted, dedupe);
        }

        let outcome = engine.sort_candidates(list, dedupe);
        if self.conservative_fallback(engine, outcome.had_unknown) {
            return list.to_owned();
        }
        outcome.join()
    }

    /// Should a list with unknown classes keep its input order instead of
    /// being sorted?
    ///
    /// Only a design system that is known to be *complete* may hoist unknown
    /// classes to the front. The rule is three-way on [`EngineOrigin`]:
    ///
    /// | origin | unknown handling |
    /// | --- | --- |
    /// | [`EngineOrigin::Project`] | official: unknown classes hoist to the front |
    /// | [`EngineOrigin::Builtin`] | keep input order |
    /// | [`EngineOrigin::ProjectPartial`] | keep input order |
    ///
    /// Hoisting is what Tailwind's own `getClassOrder` does, and it is only
    /// correct when the engine can see the whole design system: then an unknown
    /// class really is not a Tailwind utility. `Builtin` knows the preset only,
    /// so a project-custom class is unknown for the wrong reason.
    /// `ProjectPartial` means the design system is *known incomplete* (the
    /// stylesheet carries `@plugin`/`@config`, or the project is Tailwind v3),
    /// so an unknown class is far more likely to be a plugin utility this
    /// engine cannot see. Moving it ahead of the classes it was written after
    /// changes the cascade for no proven benefit, so the list is left alone.
    ///
    /// `tailwind_order = rust` still opts back into the official unknown-first
    /// behaviour for every origin, which keeps that setting meaningful.
    fn conservative_fallback(&self, engine: &NativeEngine, had_unknown: bool) -> bool {
        had_unknown && !is_complete_project(engine) && self.config.order != OrderSource::Rust
    }

    fn sort_table(&self, table: &OrderTable, list: &str, dedupe: bool) -> String {
        let parts = split_token_parts(list);
        if parts.classes.is_empty() {
            return String::new();
        }
        // `tailwind_merge` is deliberately absent here: conflict resolution
        // needs a design system to know which candidate overrides which, and
        // this backend is the CSS `@apply` order table plus the sorter's test
        // harness. Only ordinary `dedupe` applies.
        if !self.config.preserve_whitespace {
            return sort_tokens(&parts.classes, table, dedupe);
        }

        let sorted_text = sort_tokens(&parts.classes, table, false);
        let sorted: Vec<(&str, bool)> = split_classes(&sorted_text)
            .into_iter()
            .map(|class| (class, is_known(table, class)))
            .collect();
        if sorted.len() != parts.classes.len() {
            return sort_tokens(&parts.classes, table, dedupe);
        }
        join_preserved(&parts, &sorted, dedupe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> OrderTable {
        OrderTable::from_pairs([
            ("p-4".to_owned(), Some(10)),
            ("m-4".to_owned(), Some(1)),
            ("flex".to_owned(), Some(5)),
        ])
    }

    #[test]
    fn splits_without_breaking_arbitrary_values() {
        assert_eq!(
            split_classes("p-4 bg-[url('/a b.svg')] [mask-type:luminance]  flex"),
            vec![
                "p-4",
                "bg-[url('/a b.svg')]",
                "[mask-type:luminance]",
                "flex"
            ]
        );
    }

    #[test]
    fn splits_quotes_braces_escapes_and_stacked_variants() {
        assert_eq!(
            split_classes(
                r#"dark:hover:bg-[url('/a b.svg')] content-['{hello world}'] before:content-["a b"] foo\ bar p-4/50 -mt-2 !flex"#
            ),
            vec![
                "dark:hover:bg-[url('/a b.svg')]",
                "content-['{hello world}']",
                r#"before:content-["a b"]"#,
                r"foo\ bar",
                "p-4/50",
                "-mt-2",
                "!flex",
            ]
        );
    }

    #[test]
    fn splits_unicode_ellipsis() {
        assert_eq!(
            split_classes("p-4 … flex ..."),
            vec!["p-4", "…", "flex", "..."]
        );
    }

    #[test]
    fn preserves_escaped_whitespace_only_at_bracket_depth_zero() {
        assert_eq!(
            split_classes(r"a\ b c\[d\ e\] f"),
            vec![r"a\ b", r"c\[d\ e\]", "f"]
        );
    }

    #[test]
    fn unknown_classes_sort_first_stably_and_ellipsis_last() {
        assert_eq!(
            sort_class_list("p-4 flex zeta custom m-4 ...", &table(), false),
            "zeta custom m-4 flex p-4 ..."
        );
    }

    #[test]
    fn known_classes_sort_by_project_order() {
        assert_eq!(
            sort_class_list("p-4 m-4 flex", &table(), false),
            "m-4 flex p-4"
        );
    }

    #[test]
    fn dedupes_only_known_classes() {
        let table =
            OrderTable::from_pairs([("p-4".to_owned(), Some(10)), ("custom".to_owned(), None)]);
        assert_eq!(
            sort_class_list("p-4 custom p-4 custom", &table, true),
            "custom custom p-4"
        );
    }

    #[test]
    fn ellipsis_sorts_last_even_with_known_order() {
        let table = OrderTable::from_pairs([
            ("...".to_owned(), Some(0)),
            ("…".to_owned(), Some(1)),
            ("p-4".to_owned(), Some(2)),
        ]);
        assert_eq!(
            sort_class_list("... p-4 … visible", &table, false),
            "visible p-4 ... …"
        );
    }

    #[test]
    fn empty_table_falls_back_to_rust_sorter_without_panicking() {
        let output = sort_class_list("p-4 custom flex custom", &OrderTable::empty(), true);
        assert_eq!(output, "custom custom flex p-4");
    }

    #[test]
    fn non_ascii_tokens_do_not_freeze_the_whole_list() {
        assert_eq!(
            sort_class_list("p-4 flex m-4 café", &OrderTable::empty(), false),
            "café m-4 flex p-4"
        );
        assert_eq!(
            sort_class_list("p-4 flex m-4 🚀", &OrderTable::empty(), false),
            "🚀 m-4 flex p-4"
        );
    }

    #[test]
    fn non_ascii_tokens_keep_deduplication_and_idempotency() {
        let input = "p-4 custom p-4 café custom";
        let once = sort_class_list(input, &OrderTable::empty(), true);
        assert_eq!(once, "café custom custom p-4");
        assert_eq!(sort_class_list(&once, &OrderTable::empty(), true), once);

        let emoji = sort_class_list("🚀 🎉 🚀", &OrderTable::empty(), false);
        assert!(emoji.contains('🚀') && emoji.contains('🎉'), "{emoji}");
        assert_eq!(sort_class_list(&emoji, &OrderTable::empty(), false), emoji);
    }

    #[test]
    fn sorting_is_idempotent() {
        let input = "custom p-4 flex custom m-4 ... p-4";
        let once = sort_class_list(input, &table(), true);
        assert_eq!(sort_class_list(&once, &table(), true), once);
        let fallback = sort_class_list(input, &OrderTable::empty(), true);
        assert_eq!(
            sort_class_list(&fallback, &OrderTable::empty(), true),
            fallback
        );
    }

    fn sorter(merge: bool) -> Sorter {
        let table = OrderTable::from_pairs([
            ("p-4".to_owned(), Some(1)),
            ("p-2".to_owned(), Some(2)),
            ("custom".to_owned(), None),
        ]);
        Sorter::new(
            Arc::new(table),
            Config {
                merge,
                ..Config::default()
            },
        )
    }

    #[test]
    fn table_backend_ignores_tailwind_merge() {
        // `tailwind_merge` needs a design system to know which candidate
        // overrides which; this backend is the CSS `@apply` order table, so it
        // only sorts and dedupes.
        assert_eq!(sorter(false).sort_list("p-2 p-4"), "p-4 p-2");
        assert_eq!(sorter(true).sort_list("p-2 p-4"), "p-4 p-2");
        assert_eq!(
            sorter(true).sort_list("custom custom p-2"),
            "custom custom p-2"
        );
    }

    #[test]
    fn native_backend_sorts_known_classes_with_the_v4_engine() {
        let sorter = Sorter::native(Arc::new(NativeEngine::default_v4()), Config::default());
        assert_eq!(sorter.sort_list("p-4 m-2 flex"), "m-2 flex p-4");
        assert_eq!(
            sorter.sort_list("text-red-500 bg-blue-500 border"),
            "border bg-blue-500 text-red-500"
        );
    }

    #[test]
    fn builtin_unknown_classes_keep_input_order_in_auto_mode() {
        let sorter = Sorter::native(Arc::new(NativeEngine::default_v4()), Config::default());
        for input in [
            "p-4 m-2 flex custom",
            "custom p-4 custom p-4",
            "project-card rounded-card bg-brand-500 p-4",
        ] {
            assert_eq!(sorter.sort_list(input), input, "{input}");
        }
    }

    #[test]
    fn rust_order_source_keeps_official_unknown_first() {
        let sorter = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                order: OrderSource::Rust,
                ..Config::default()
            },
        );
        assert_eq!(
            sorter.sort_list("custom p-4 zzz m-2 flex"),
            "custom zzz m-2 flex p-4"
        );
        assert_eq!(
            sorter.sort_list("custom p-4 custom p-4"),
            "custom custom p-4",
            "official Rust behavior dedupes known classes only"
        );
    }

    fn project_engine() -> NativeEngine {
        let theme = crate::project::ThemeModel {
            version: Some(4),
            theme: vec![crate::project::ThemeVariable {
                name: "--color-brand-500".to_owned(),
                value: "oklch(0.62 0.19 259)".to_owned(),
                options: Vec::new(),
            }],
            ..crate::project::ThemeModel::default()
        };
        NativeEngine::from_theme(&theme, crate::engine::EngineOptions::default())
            .expect("project engine")
    }

    fn spacing_engine(spacing: &str) -> NativeEngine {
        let theme = crate::project::ThemeModel {
            version: Some(4),
            theme: vec![crate::project::ThemeVariable {
                name: "--spacing".to_owned(),
                value: spacing.to_owned(),
                options: Vec::new(),
            }],
            ..crate::project::ThemeModel::default()
        };
        NativeEngine::from_theme(&theme, crate::engine::EngineOptions::default())
            .expect("spacing engine")
    }

    /// A project design that declares one `@utility`.
    fn utility_engine(name: &str) -> NativeEngine {
        let theme = crate::project::ThemeModel {
            version: Some(4),
            utilities: vec![crate::project::UtilityDefinition {
                name: name.to_owned(),
                declarations: vec![("padding".to_owned(), "1rem".to_owned())],
                body: "padding: 1rem;".to_owned(),
            }],
            ..crate::project::ThemeModel::default()
        };
        NativeEngine::from_theme(&theme, crate::engine::EngineOptions::default())
            .expect("utility engine")
    }

    /// `(collapse = true, canonicalize = true)` on the same engine, so a test
    /// can prove "blocked" means "identical to the plain canonicalized sort".
    fn collapse_vs_plain(engine: NativeEngine, input: &str) -> (String, String) {
        let collapsed = Sorter::native(
            Arc::new(engine.clone()),
            Config {
                collapse: true,
                ..Config::default()
            },
        );
        let plain = Sorter::native(
            Arc::new(engine),
            Config {
                canonicalize: true,
                ..Config::default()
            },
        );
        (collapsed.sort_list(input), plain.sort_list(input))
    }

    #[test]
    fn a_project_utility_on_a_collapsible_root_blocks_the_collapse() {
        // Deliberately unsorted, so "still sorted" is observable.
        let input = "pl-2 pb-2 pr-2 pt-2";

        let (blocked, plain) = collapse_vs_plain(utility_engine("p-*"), input);
        assert_eq!(blocked, "pt-2 pr-2 pb-2 pl-2", "still canonicalized+sorted");
        assert_eq!(blocked, plain, "a blocked collapse changes nothing extra");

        let (margin_blocked, margin_plain) = collapse_vs_plain(utility_engine("m-*"), "ml-2 mr-2");
        assert_eq!(margin_blocked, margin_plain);
        assert_ne!(margin_blocked, "mx-2", "`@utility m-*` redefines `mx`");

        // The same fixture without a project utility collapses.
        assert_eq!(collapse_vs_plain(project_engine(), input).0, "p-2");
        // An unrelated `@utility` is not a reason to skip the collapse.
        assert_eq!(
            collapse_vs_plain(utility_engine("content-auto"), input).0,
            "p-2"
        );
    }

    #[test]
    fn every_root_collapse_can_emit_is_gated() {
        // Each pair is `(input, root the collapse emits)`, derived from
        // `Family::root(All|X|Y)` in `canonicalize/mod.rs`. A root missing from
        // `COLLAPSIBLE_ROOTS` would let `@utility <root>[-*]` through unseen.
        for (input, root) in [
            ("mt-2 mr-2 mb-2 ml-2", "m"),
            ("mt-2 mb-2", "my"),
            ("ml-2 mr-2", "mx"),
            ("pt-2 pr-2 pb-2 pl-2", "p"),
            ("pt-2 pb-2", "py"),
            ("pl-2 pr-2", "px"),
            ("top-2 right-2 bottom-2 left-2", "inset"),
            ("inset-x-2 inset-y-2", "inset"),
            ("top-2 bottom-2", "inset-y"),
            ("left-2 right-2", "inset-x"),
            ("gap-x-2 gap-y-2", "gap"),
            ("border-spacing-x-2 border-spacing-y-2", "border-spacing"),
            (
                "scroll-mt-2 scroll-mr-2 scroll-mb-2 scroll-ml-2",
                "scroll-m",
            ),
            ("scroll-mt-2 scroll-mb-2", "scroll-my"),
            ("scroll-ml-2 scroll-mr-2", "scroll-mx"),
            (
                "scroll-pt-2 scroll-pr-2 scroll-pb-2 scroll-pl-2",
                "scroll-p",
            ),
            ("scroll-pt-2 scroll-pb-2", "scroll-py"),
            ("scroll-pl-2 scroll-pr-2", "scroll-px"),
        ] {
            assert!(
                COLLAPSIBLE_ROOTS.contains(&root),
                "{root} must be gated: {input} collapses to it"
            );
            let collapsed = Sorter::native(
                Arc::new(NativeEngine::default_v4()),
                Config {
                    collapse: true,
                    ..Config::default()
                },
            )
            .sort_list(input);
            assert_eq!(collapsed, format!("{root}-2"), "{input}");
        }

        let mut unique = COLLAPSIBLE_ROOTS.to_vec();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), COLLAPSIBLE_ROOTS.len(), "duplicate root");
    }

    #[test]
    fn tailwind_collapse_implies_canonicalize() {
        let collapse = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                collapse: true,
                ..Config::default()
            },
        );
        // Canonicalization ran even though `tailwind_canonicalize` is false.
        assert_eq!(collapse.sort_list("mt-[0.5rem]"), "mt-2");
        // ... and the collapse modifier did too.
        assert_eq!(collapse.sort_list("px-4 py-4"), "p-4");
        assert_eq!(collapse.sort_list("mx-6 my-6"), "m-6");

        let logical = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                collapse_logical: true,
                ..Config::default()
            },
        );
        assert_eq!(logical.sort_list("mt-[0.5rem]"), "mt-2");
        assert_eq!(logical.sort_list("ps-4 pe-4"), "px-4");
        // The logical flag alone does not merge physical sides.
        let plain = Sorter::native(Arc::new(NativeEngine::default_v4()), Config::default());
        assert_eq!(logical.sort_list("px-4 py-4"), plain.sort_list("px-4 py-4"));
    }

    #[test]
    fn collapse_is_rejected_when_it_introduces_an_unknown() {
        // A design can know `px-4`/`py-4` while not knowing the shorthand the
        // collapse emits; a project's `@apply` order table is exactly such a
        // design, because it lists the classes the project actually uses. The
        // native presets derive every side of a family from the same scale, so
        // they cannot be used to construct this gap (verified: `p-N`/`px-N`
        // are known or unknown together for v3, v4 and `ProjectPartial`).
        let table =
            OrderTable::from_pairs([("px-4".to_owned(), Some(2)), ("py-4".to_owned(), Some(3))]);
        let sorter = Sorter::new(
            Arc::new(table),
            Config {
                collapse: true,
                ..Config::default()
            },
        );
        // `p-4` is invented and unknown: reverted to the non-collapsed rewrite,
        // which then sorts normally.
        assert_eq!(sorter.sort_list("py-4 px-4"), "px-4 py-4");

        // A *pre-existing* unknown is not a licence to invent one too.
        assert_eq!(sorter.sort_list("py-4 custom px-4"), "custom px-4 py-4");
        assert_eq!(sorter.sort_list("custom py-4 px-4"), "custom px-4 py-4");

        // Rejection is stable: the second pass invents `p-4` again, rejects
        // again, and returns the same sorted list.
        for input in ["py-4 px-4", "py-4 custom px-4"] {
            let once = sorter.sort_list(input);
            assert_eq!(sorter.sort_list(&once), once, "{input}");
        }
    }

    #[test]
    fn collapse_still_runs_when_everything_is_known() {
        let collapse = Sorter::native(
            Arc::new(project_engine()),
            Config {
                collapse: true,
                ..Config::default()
            },
        );
        assert_eq!(collapse.sort_list("px-4 py-4 mt-2"), "mt-2 p-4");
        assert_eq!(collapse.sort_list("mx-[8px] my-[8px]"), "m-2");

        // The table equivalent, with the shorthand present in the design.
        let table = OrderTable::from_pairs([
            ("px-4".to_owned(), Some(2)),
            ("py-4".to_owned(), Some(3)),
            ("p-4".to_owned(), Some(1)),
        ]);
        let sorter = Sorter::new(
            Arc::new(table),
            Config {
                collapse: true,
                ..Config::default()
            },
        );
        assert_eq!(sorter.sort_list("py-4 px-4"), "p-4");
    }

    #[test]
    fn collapse_does_not_freeze_a_list_that_already_has_an_unknown() {
        // Reported repro: one unknown class and nothing collapsible, so the
        // only thing `tailwind_collapse` may do here is canonicalize. The old
        // gate saw the pre-existing unknown in both rewrites, called the
        // collapse unproven and returned the input untouched, which silently
        // disabled sorting for every list holding any unknown class.
        let repro = "flex items-center gap-2 custom-scrollbar p-4";
        let collapse = Sorter::native(
            Arc::new(project_engine()),
            Config {
                collapse: true,
                ..Config::default()
            },
        );
        let canonicalize = Sorter::native(
            Arc::new(project_engine()),
            Config {
                canonicalize: true,
                ..Config::default()
            },
        );
        assert_eq!(
            collapse.sort_list(repro),
            "custom-scrollbar flex items-center gap-2 p-4"
        );
        assert_eq!(collapse.sort_list(repro), canonicalize.sort_list(repro));

        // Every origin must agree with plain canonicalization on a list the
        // collapse cannot touch. `Builtin`/`ProjectPartial` still keep the
        // input order, but that is the ordering rule for unknown classes, not
        // this gate.
        for engine in [
            NativeEngine::default_v4(),
            NativeEngine::v3(),
            project_engine().mark_partial(),
        ] {
            let collapse = Sorter::native(
                Arc::new(engine.clone()),
                Config {
                    collapse: true,
                    ..Config::default()
                },
            );
            let canonicalize = Sorter::native(
                Arc::new(engine),
                Config {
                    canonicalize: true,
                    ..Config::default()
                },
            );
            assert_eq!(collapse.sort_list(repro), canonicalize.sort_list(repro));
        }
    }

    #[test]
    fn collapse_is_idempotent_over_a_mixed_list() {
        let sorter = Sorter::native(
            Arc::new(project_engine()),
            Config {
                collapse: true,
                ..Config::default()
            },
        );
        for (input, expected) in [
            // Nothing collapsible: sorted, not frozen.
            (
                "flex items-center gap-2 custom-scrollbar p-4",
                "custom-scrollbar flex items-center gap-2 p-4",
            ),
            // Spacing rewrite + collapse + unknown ordering in one list.
            (
                "mt-[0.5rem] px-6 custom-scrollbar py-6 flex",
                "custom-scrollbar mt-2 flex p-6",
            ),
            // Collapse kept: the classes it invents are known.
            ("custom-scrollbar px-6 py-6", "custom-scrollbar p-6"),
            (
                "p-[16px] custom-scrollbar mx-[8px] my-[8px]",
                "custom-scrollbar m-2 p-4",
            ),
        ] {
            let once = sorter.sort_list(input);
            assert_eq!(once, expected, "{input}");
            assert_eq!(sorter.sort_list(&once), once, "{input} is idempotent");
        }
    }

    #[test]
    fn spacing_rewrite_is_disabled_when_the_theme_overrides_spacing() {
        let canonicalize = |engine: NativeEngine| {
            Sorter::native(
                Arc::new(engine),
                Config {
                    canonicalize: true,
                    ..Config::default()
                },
            )
        };

        // Built-in `0.25rem`: 3px is 0.1875rem, so `0.75` steps.
        assert_eq!(
            canonicalize(NativeEngine::default_v4()).sort_list("p-[3px]"),
            "p-0.75"
        );
        // A provable override is used: 4px = 0.25rem = exactly half a 0.5rem
        // step, and 16px = 1rem = two steps.
        assert_eq!(
            canonicalize(spacing_engine("0.5rem")).sort_list("p-[4px]"),
            "p-0.5"
        );
        assert_eq!(
            canonicalize(spacing_engine("0.5rem")).sort_list("mt-[16px]"),
            "mt-2"
        );
        // A derived scale cannot be proven, so spacing is left alone.
        for derived in ["calc(0.25rem * 2)", "var(--my-spacing)", "50%"] {
            assert_eq!(
                canonicalize(spacing_engine(derived)).sort_list("p-[3px]"),
                "p-[3px]",
                "{derived} must not be rewritten"
            );
        }

        // `spacing_overridden() == true` with `spacing_scale() == None`
        // disables the rewrite for the whole list: it never falls back to the
        // built-in `0.25rem`. Pinned because a black-box report claimed
        // `--spacing: nonsense` silently rewrote as if the scale were 0.25rem.
        for unprovable in [
            "nonsense",
            "calc(0.25rem * 2)",
            "var(--my-spacing)",
            "50%",
            // Not a plain `Nrem` scalar, and not a positive one either: the
            // sorter must not divide by it. NOTE: `spacing_scale()` currently
            // answers `Some(0.0)` for `0.rem` and `Some(-0.25)` for
            // `-0.25rem` (the engine accepts `0.`/a leading `-` as a number);
            // `canonicalize` then refuses the non-positive scale. The accessor
            // fix belongs to the engine owner, this test pins the user-visible
            // outcome only.
            "0.rem",
            "-0.25rem",
        ] {
            let engine = spacing_engine(unprovable);
            assert!(
                engine.spacing_overridden(),
                "{unprovable} was declared, so the built-in value is not in effect"
            );
            let sorter = canonicalize(engine);
            for input in ["p-[3px]", "mt-[16px]", "p-[16px]", "mt-[0.5rem]"] {
                assert_eq!(
                    sorter.sort_list(input),
                    input,
                    "--spacing: {unprovable} must disable the spacing rewrite entirely"
                );
            }
        }
    }

    #[test]
    fn table_backend_never_fabricates_a_spacing_scale() {
        // Both classes exist in the table, so nothing else stops the rewrite.
        let table = OrderTable::from_pairs([
            ("p-[3px]".to_owned(), Some(1)),
            ("p-0.75".to_owned(), Some(2)),
        ]);
        let sorter = Sorter::new(
            Arc::new(table),
            Config {
                canonicalize: true,
                ..Config::default()
            },
        );
        assert_eq!(
            sorter.sort_list("p-[3px]"),
            "p-[3px]",
            "the `@apply` order table cannot prove a spacing scale"
        );
    }

    #[test]
    fn project_design_keeps_official_unknown_first() {
        let sorter = Sorter::native(Arc::new(project_engine()), Config::default());
        assert_eq!(
            sorter.sort_list("custom p-4 m-2 bg-brand-500"),
            "custom m-2 bg-brand-500 p-4"
        );
        assert_eq!(
            sorter.sort_list("custom bg-brand-500 p-4 custom"),
            "custom custom bg-brand-500 p-4"
        );
        assert_eq!(
            sorter.sort_list("p-4 flex m-2 prose"),
            "prose m-2 flex p-4",
            "a complete project design hoists unknown classes"
        );
    }

    /// The conservative fallback is three-way: only a *complete* project design
    /// may hoist unknown classes.
    #[test]
    fn unknown_classes_keep_input_order_unless_the_design_is_complete() {
        let input = "p-4 flex m-2 prose";
        let sorter_for = |engine: NativeEngine| Sorter::native(Arc::new(engine), Config::default());

        assert_eq!(
            sorter_for(NativeEngine::default_v4()).sort_list(input),
            input,
            "builtin preset: keep input order"
        );
        assert_eq!(
            sorter_for(project_engine().mark_partial()).sort_list(input),
            input,
            "incomplete project design: keep input order"
        );
        assert_eq!(
            sorter_for(project_engine()).sort_list(input),
            "prose m-2 flex p-4",
            "complete project design: official unknown-first"
        );
    }

    #[test]
    fn project_partial_unknown_classes_keep_input_order_in_auto_mode() {
        let sorter = Sorter::native(Arc::new(project_engine().mark_partial()), Config::default());
        for input in [
            "p-4 flex m-2 prose",
            "custom p-4 m-2",
            "p-4 m-2 flex custom",
            "rounded-card bg-brand-500 custom p-4",
        ] {
            assert_eq!(sorter.sort_list(input), input, "{input}");
        }
    }

    #[test]
    fn project_partial_still_sorts_known_classes() {
        let sorter = Sorter::native(Arc::new(project_engine().mark_partial()), Config::default());
        assert_eq!(sorter.sort_list("p-4 m-2 flex"), "m-2 flex p-4");
        assert_eq!(
            sorter.sort_list("p-4 m-2 bg-brand-500"),
            "m-2 bg-brand-500 p-4"
        );
    }

    #[test]
    fn project_partial_sorts_with_rust_order_source() {
        let sorter = Sorter::native(
            Arc::new(project_engine().mark_partial()),
            Config {
                order: OrderSource::Rust,
                ..Config::default()
            },
        );
        assert_eq!(
            sorter.sort_list("p-4 flex m-2 prose"),
            "prose m-2 flex p-4",
            "tailwind_order = rust opts out of the conservative fallback"
        );
    }

    #[test]
    fn preserve_whitespace_keeps_separators_in_position() {
        let sorter = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                preserve_whitespace: true,
                ..Config::default()
            },
        );
        assert_eq!(sorter.sort_list("p-4   m-2\tflex"), "m-2   flex\tp-4");
        assert_eq!(sorter.sort_list("  p-4 m-2  "), "  m-2 p-4  ");
        assert_eq!(sorter.sort_list("p-4\n m-2"), "m-2\n p-4");
        assert_eq!(
            sorter.sort_list("p-4  p-4   m-2"),
            "m-2  p-4",
            "a removed duplicate also removes its separator position"
        );
    }

    #[test]
    fn preserve_whitespace_keeps_unknown_fallback_byte_for_byte() {
        let sorter = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                preserve_whitespace: true,
                ..Config::default()
            },
        );
        assert_eq!(sorter.sort_list("p-4\tcustom  flex"), "p-4\tcustom  flex");
    }

    #[test]
    fn canonicalize_runs_before_native_sorting_and_is_idempotent() {
        let sorter = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                canonicalize: true,
                ..Config::default()
            },
        );
        let once = sorter.sort_list("mt-[0.5rem] p-[16px] !flex");
        assert_eq!(once, "mt-2 flex! p-4");
        assert_eq!(sorter.sort_list(&once), once);
    }

    #[test]
    fn canonicalize_still_returns_input_order_when_unknown_is_present() {
        let sorter = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                canonicalize: true,
                ..Config::default()
            },
        );
        assert_eq!(
            sorter.sort_list("mt-[0.5rem] p-[16px] zzz"),
            "mt-2 p-4 zzz",
            "canonicalization is opt-in and independent of ordering"
        );
    }

    #[test]
    fn canonicalize_with_only_known_classes_sorts_after_rewriting() {
        let sorter = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                canonicalize: true,
                ..Config::default()
            },
        );
        assert_eq!(sorter.sort_list("p-[16px] m-[8px] flex"), "m-2 flex p-4");
    }

    #[test]
    fn table_backend_preserves_whitespace_too() {
        let table = OrderTable::from_pairs([
            ("p-4".to_owned(), Some(1)),
            ("m-2".to_owned(), Some(2)),
            ("custom".to_owned(), None),
        ]);
        let sorter = Sorter::new(
            Arc::new(table),
            Config {
                preserve_whitespace: true,
                ..Config::default()
            },
        );
        assert_eq!(sorter.sort_list("p-4  m-2\tcustom"), "custom  p-4\tm-2");
    }

    #[test]
    fn native_merge_is_opt_in_and_uses_the_rust_merger() {
        let merged = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                merge: true,
                order: OrderSource::Rust,
                ..Config::default()
            },
        );
        let plain = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                order: OrderSource::Rust,
                ..Config::default()
            },
        );
        assert_eq!(plain.sort_list("p-2 p-4"), "p-2 p-4");
        assert_eq!(merged.sort_list("p-2 p-4"), "p-4");
        assert_eq!(merged.sort_list("custom p-2 p-4"), "custom p-4");
        assert_eq!(
            merged.sort_list("custom p-2 p-4"),
            merged.sort_list(&merged.sort_list("custom p-2 p-4")),
            "merge+sort is idempotent"
        );
    }

    #[test]
    fn native_merge_keeps_input_when_builtin_order_is_conservative() {
        let sorter = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                merge: true,
                ..Config::default()
            },
        );
        assert_eq!(sorter.sort_list("custom p-2 p-4"), "custom p-2 p-4");
    }

    #[test]
    fn merge_is_skipped_when_whitespace_is_preserved() {
        // `merge` drops tokens, so it cannot keep a specific separator at a
        // specific position. Setting both options therefore skips merge; the
        // pair is not resolved and the original double space survives.
        let both = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                merge: true,
                preserve_whitespace: true,
                order: OrderSource::Rust,
                ..Config::default()
            },
        );
        assert_eq!(both.sort_list("p-2  p-4"), "p-2  p-4");

        // Identical to `preserve_whitespace` alone.
        let preserved = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                preserve_whitespace: true,
                ..Config::default()
            },
        );
        assert_eq!(both.sort_list("p-2  p-4"), preserved.sort_list("p-2  p-4"));

        // Without whitespace preservation the same pair merges.
        let merged = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                merge: true,
                order: OrderSource::Rust,
                ..Config::default()
            },
        );
        assert_eq!(merged.sort_list("p-2 p-4"), "p-4");
    }

    #[test]
    fn preserve_duplicates_wins_over_dedupe() {
        let table =
            OrderTable::from_pairs([("p-4".to_owned(), Some(1)), ("custom".to_owned(), None)]);
        let sorter = Sorter::new(
            Arc::new(table),
            Config {
                dedupe: true,
                preserve_duplicates: true,
                ..Config::default()
            },
        );
        assert_eq!(
            sorter.sort_list("p-4 custom p-4 custom"),
            "custom custom p-4 p-4"
        );
    }
}
