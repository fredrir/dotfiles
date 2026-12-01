use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use rustywind_core::pattern_sorter::PatternSorter;

use crate::config::{Config, OrderSource};
use crate::engine::NativeEngine;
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
        let canonical;
        let list = if self.config.canonicalize {
            canonical = match &self.backend {
                Backend::Native(engine) => engine.canonicalize_list(list),
                Backend::Table(_) => crate::canonicalize::canonicalize_list(
                    list,
                    &crate::canonicalize::Options::default(),
                ),
            };
            canonical.as_str()
        } else {
            list
        };
        let dedupe = self.config.dedupe && !self.config.preserve_duplicates;
        match &self.backend {
            Backend::Native(engine) => self.sort_native(engine, list, dedupe),
            Backend::Table(table) => self.sort_table(table, list, dedupe),
        }
    }

    fn sort_native(&self, engine: &NativeEngine, list: &str, dedupe: bool) -> String {
        if self.config.merge && !self.config.preserve_whitespace {
            let tokens = split_classes(list);
            if tokens.len() > 1 {
                // The Rust merger only needs a known/unknown answer per token;
                // its order values are never read.
                let mut known = OrderTable::empty();
                for token in &tokens {
                    let order = engine.is_known(token).then_some(0);
                    known.insert(*token, order);
                }
                let merged = crate::merge::merge_tokens(&tokens, &known);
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

    /// Built-in order has no project design behind it. Reordering a list that
    /// contains project-custom classes would hoist them to the front, so keep
    /// the input order instead. `tailwind_order = rust` opts back into the
    /// official unknown-first behavior, while a project design always uses it.
    fn conservative_fallback(&self, engine: &NativeEngine, had_unknown: bool) -> bool {
        had_unknown && engine.is_builtin() && self.config.order != OrderSource::Rust
    }

    fn sort_table(&self, table: &OrderTable, list: &str, dedupe: bool) -> String {
        let parts = split_token_parts(list);
        if parts.classes.is_empty() {
            return String::new();
        }
        if self.config.merge && parts.classes.len() > 1 {
            let merged = crate::merge::merge_tokens(&parts.classes, table);
            return sort_tokens(&merged, table, dedupe);
        }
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
    fn merge_is_opt_in_and_uses_the_rust_merger() {
        assert_eq!(sorter(false).sort_list("p-2 p-4"), "p-4 p-2");
        assert_eq!(sorter(true).sort_list("p-2 p-4"), "p-4");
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
