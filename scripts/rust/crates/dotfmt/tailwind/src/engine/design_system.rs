//! The Tailwind CSS v4 design system shared by candidate resolution and
//! sorting.
//!
//! This is Biome's native v4 design system adapted to dotfmt's neutral
//! [`ThemeModel`]: the default configuration comes from the generated preset,
//! and a project stylesheet contributes `@theme` values, `@utility`
//! definitions, `@custom-variant` names, and its prefix/important settings.
//! Candidate resolution consults this type before the generated defaults:
//! theme values make classes like `bg-brand` known, `@utility` rules add static
//! and functional utilities, custom variants get an order, and breakpoint and
//! container values change how size variants compare.
//!
//! Lowering is pure Rust and does not execute any JavaScript.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use biome_tailwind_parser::{BaseNameStore, TailwindParserOptions};
use biome_tailwind_syntax::metadata::BASENAMES_WITH_DASHES;

use crate::project::{ThemeModel, ThemeVariable, UtilityDefinition};

use super::EngineError;
use super::preset::PROPERTY_INDEX;
use super::preset_types::{CssDataType, ThemeNamespace};

/// How a configured class prefix joins the utility name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrefixStyle {
    /// Tailwind v4: the prefix is a separator-separated first token, `tw:`.
    Separator,
    /// Tailwind v3: the prefix is concatenated with the utility name,
    /// `tw-` + `p-4` = `tw-p-4`, and follows the variants and the negative
    /// sign (`hover:tw-flex`, `-tw-mt-2`).
    Concatenated,
}

/// The parts of a project's Tailwind CSS configuration that change which
/// classes Tailwind knows and the CSS it generates for them. The default value
/// describes the built-in Tailwind v4 configuration; [`Self::v3`] describes the
/// built-in Tailwind v3 configuration.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct TailwindDesignSystem {
    theme: HashMap<ThemeNamespace, ThemeValues>,
    /// Every theme variable the stylesheet defines, such as
    /// `--percentage-50`, including those outside the known namespaces, mapped
    /// to the value in effect (an `initial` reset removes the entry).
    theme_variables: HashMap<Box<str>, Box<str>>,
    /// The subset of [Self::theme_variables] declared by an `@theme default`
    /// block.
    default_theme_variables: HashSet<Box<str>>,
    /// Variables removed one at a time with `value: initial`, including names
    /// that only the built-in theme defines, such as `--spacing`.
    removed_theme_variables: HashSet<Box<str>>,
    /// `Some(3)` for the built-in Tailwind v3 design system, `None` for v4.
    version: Option<u32>,
    utilities: HashMap<Box<str>, CustomUtility>,
    /// Utilities declared with `@utility <name>-*`, by name. A negative
    /// utility's name keeps its sign, as in `-zoom-in`. Tailwind compiles
    /// every definition of a name.
    functional_utilities: HashMap<Box<str>, Vec<CustomFunctionalUtility>>,
    /// The names of [Self::functional_utilities] without their sign.
    functional_roots: HashSet<Box<str>>,
    /// Custom variant names, mapped to their declaration index. Tailwind
    /// registers them after its own variants, in declaration order.
    variants: HashMap<Box<str>, u16>,
    /// The built-in dashed basenames and the roots of the stylesheet's
    /// functional utilities, when it declares any with a dash.
    base_names: Option<BaseNameStore>,
    /// The class prefix configured by `@import`/`@theme`/config.
    pub(super) prefix: Option<String>,
    /// Whether generated utilities are important by default.
    pub(super) important: bool,
}

#[derive(Debug, Default, Eq, PartialEq)]
struct ThemeValues {
    /// Whether `--<namespace>-*: initial` removed the default values.
    reset: bool,
    /// Keys defined by the stylesheet, mapped to their values.
    values: HashMap<Box<str>, Box<str>>,
    /// The subset of [Self::values] declared by an `@theme default` block.
    defaults: HashSet<Box<str>>,
    /// Keys removed one at a time, as in `--color-red-500: initial`.
    removed: HashSet<Box<str>>,
}

/// A static utility declared with `@utility`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CustomUtility {
    /// Ascending indices into Tailwind's property order of the properties the
    /// utility sets.
    pub(super) signature: Box<[u16]>,
    /// The number of declarations, Tailwind's tie-break after the signature.
    pub(super) count: u8,
    /// See [declared_properties]. `None` as well when the stylesheet declares
    /// the name more than once.
    pub(super) properties: Option<Arc<[Box<str>]>>,
}

/// A utility declared with `@utility <name>-*`.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct CustomFunctionalUtility {
    /// The declarations, including those of nested rules, in source order.
    pub(super) declarations: Box<[CustomDeclaration]>,
    /// Whether the rule holds only plain declarations, with no nested rule or
    /// at-rule such as `@apply`.
    pub(super) has_only_declarations: bool,
}

/// A declaration of a [CustomFunctionalUtility].
#[derive(Debug, Eq, PartialEq)]
pub(super) struct CustomDeclaration {
    /// The property name, such as `tab-size` or `--tw-enter-opacity`.
    pub(super) name: Box<str>,
    /// The index of the property in Tailwind's property order, or `None` for
    /// a custom property or a property outside the order.
    pub(super) property: Option<u16>,
    /// The `--value(…)` and `--modifier(…)` functions of the value, in source
    /// order.
    pub(super) functions: Box<[ValueFunction]>,
}

/// A `--value(…)` or `--modifier(…)` function.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct ValueFunction {
    pub(super) is_modifier: bool,
    pub(super) arguments: Box<[ValueArgument]>,
}

/// An argument of a [ValueFunction] that Tailwind can match a value against.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum ValueArgument {
    /// A bare value of a type, such as `integer` in `--value(integer)`.
    Bare(BareValueType),
    /// Any arbitrary value: `--value([*])`.
    AnyArbitrary,
    /// An arbitrary value of a type, such as `length` in `--value([length])`,
    /// or `None` for a type Tailwind can't infer, such as `duration`.
    Arbitrary(Option<CssDataType>),
    /// A key of a theme namespace, such as `--tab-size` in
    /// `--value(--tab-size-*)`.
    Theme(Box<str>),
    /// A literal value, such as `auto` in `--value("auto")`.
    Literal(Box<str>),
}

/// The bare value types `--value(…)` accepts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BareValueType {
    Integer,
    Number,
    Percentage,
    Ratio,
}

/// What the stylesheet says about a theme key.
pub(super) enum ThemeLookup<'a> {
    /// The stylesheet defines the key with this value.
    Defined(&'a str),
    /// The stylesheet removed the key, or the namespace's default values, and
    /// didn't define the key again.
    Removed,
    /// The default configuration decides.
    Default,
}

static DEFAULT: LazyLock<TailwindDesignSystem> = LazyLock::new(TailwindDesignSystem::default);

impl TailwindDesignSystem {
    /// The default configuration, for analyses without a stylesheet.
    pub fn default_ref() -> &'static Self {
        &DEFAULT
    }

    /// The built-in Tailwind CSS v3 design system. Its ordering comes from
    /// `v3_order`; the theme values here only serve option lookups such as
    /// [`Self::theme_value`].
    pub fn v3() -> Self {
        Self {
            version: Some(3),
            ..Self::default()
        }
    }

    /// Reads a project stylesheet model into a design system. The result
    /// describes the default configuration when the model has no theme,
    /// utilities, or variants.
    pub fn from_theme(theme: &ThemeModel) -> Result<Self, EngineError> {
        Self::build(theme, Self::default())
    }

    /// Reads a project stylesheet model on top of the built-in v3 design
    /// system.
    pub fn from_theme_v3(theme: &ThemeModel) -> Result<Self, EngineError> {
        Self::build(theme, Self::v3())
    }

    fn build(theme: &ThemeModel, mut design: Self) -> Result<Self, EngineError> {
        design.prefix = normalize_prefix(theme.prefix.as_deref(), design.version);
        design.important = theme.important;

        for variable in &theme.theme {
            design.apply_theme_options(&variable.options);
            design.add_theme_variable_with_options(
                variable.name.trim(),
                variable.value.trim(),
                is_default_theme_variable(variable),
            );
        }
        for utility in &theme.utilities {
            design.add_utility_definition(utility);
        }
        for variant in &theme.variants {
            design.add_variant(variant.name.trim());
        }
        design.rebuild_base_names();
        Ok(design)
    }

    /// Whether the design system has nothing beyond the default configuration.
    pub fn is_default(&self) -> bool {
        self.theme.is_empty()
            && self.utilities.is_empty()
            && self.functional_utilities.is_empty()
            && self.variants.is_empty()
    }

    /// The Tailwind major version this design system describes: `Some(3)` for
    /// the built-in v3 order, `None` for v4.
    pub fn version(&self) -> Option<u32> {
        self.version
    }

    /// The configured class prefix, if any.
    pub fn prefix(&self) -> Option<&str> {
        self.prefix.as_deref()
    }

    /// The configured class prefix and how it joins the utility name, if any.
    pub fn prefix_style(&self) -> Option<(PrefixStyle, &str)> {
        let prefix = self.prefix.as_deref()?;
        Some((
            if self.version == Some(3) {
                PrefixStyle::Concatenated
            } else {
                PrefixStyle::Separator
            },
            prefix,
        ))
    }

    /// The v3 prefix as a candidate spells it, with the separator that joins it
    /// to the utility name (`tw-`), or `None` outside a v3 prefix project.
    ///
    /// Discovery yields the configured prefix without its trailing separator
    /// (`tw`), while v3 classes concatenate the two (`tw-p-4`). A stored prefix
    /// that already ends with `-` or `_` (a raw `tailwind.config.js` value) is
    /// used as written. v4 uses [`Self::prefix_style`] and its `:` separator
    /// instead.
    pub(crate) fn concatenated_prefix(&self) -> Option<Cow<'_, str>> {
        if self.version != Some(3) {
            return None;
        }
        let prefix = self.prefix.as_deref()?;
        Some(if prefix.ends_with('-') || prefix.ends_with('_') {
            Cow::Borrowed(prefix)
        } else {
            Cow::Owned(format!("{prefix}-"))
        })
    }

    /// The value in effect for a theme variable, such as `0.25rem` for
    /// `--spacing`. `initial` resets and namespace resets remove the entry, so
    /// this is always the effective value.
    ///
    /// The built-in themes declare `--spacing` as a bare value rather than a
    /// scale, so both built-in versions answer it without a stylesheet.
    pub fn theme_value(&self, name: &str) -> Option<&str> {
        if let Some(value) = self.theme_variables.get(name) {
            return Some(value);
        }
        if self.removed_theme_variables.contains(name) {
            return None;
        }
        // A namespace reset removes the built-in value too.
        let reset = name
            .strip_prefix("--")
            .and_then(|rest| rest.split('-').next())
            .is_some_and(|namespace| {
                ThemeNamespace::from_css_name(namespace)
                    .is_some_and(|namespace| self.theme.get(&namespace).is_some_and(|v| v.reset))
            });
        match name {
            "--spacing" if !reset => Some("0.25rem"),
            _ => None,
        }
    }

    /// Whether the stylesheet touched `name` at all: declared it, or removed it
    /// with `value: initial`. A caller that must not inherit a built-in value
    /// has to check this before trusting [`Self::theme_value`].
    pub fn theme_touched(&self, name: &str) -> bool {
        self.theme_variables.contains_key(name) || self.removed_theme_variables.contains(name)
    }

    /// Whether the stylesheet declares `@utility <root>` or
    /// `@utility <root>-*`, so a caller must not treat the family as a pure
    /// built-in.
    pub fn is_project_utility(&self, root: &str) -> bool {
        self.utilities.contains_key(root) || self.functional_roots.contains(root)
    }

    /// The longest `@utility <root>-*` root that `name` carries, such as `tab`
    /// for `tab-4`.
    pub(super) fn project_functional_root<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        self.functional_roots
            .iter()
            .map(AsRef::as_ref)
            .filter(|root| {
                name.strip_prefix(root)
                    .is_some_and(|rest| rest.starts_with('-'))
            })
            .max_by_key(|root| root.len())
    }

    /// Whether generated utilities are important by default.
    pub fn important(&self) -> bool {
        self.important
    }

    /// Overrides the class prefix, for example from engine options.
    pub fn set_prefix(&mut self, prefix: Option<String>) {
        self.prefix = normalize_prefix(prefix.as_deref(), self.version);
    }

    /// Overrides the important setting, for example from engine options.
    pub fn set_important(&mut self, important: bool) {
        self.important = important;
    }

    fn apply_theme_options(&mut self, options: &[String]) {
        for option in options {
            let option = option.trim();
            let lower = option.to_ascii_lowercase();
            if lower == "important" {
                self.important = true;
            } else if let Some(inner) = lower
                .starts_with("prefix(")
                .then_some(option)
                .and_then(|option| option.strip_prefix("prefix("))
                .and_then(|option| option.strip_suffix(')'))
            {
                self.prefix = normalize_prefix(Some(inner), self.version);
            }
        }
    }

    /// Records a theme variable such as `--color-brand: #00f`. The value
    /// `initial` removes the key, as in `--color-red-500: initial`, while
    /// `--color-*: initial` and `--*: initial` reset namespaces.
    pub fn add_theme_variable(&mut self, name: &str, value: &str) {
        self.add_theme_variable_with_options(name, value, false);
    }

    fn add_theme_variable_with_options(&mut self, name: &str, value: &str, is_default: bool) {
        let name = name.trim();
        let value = value.trim();
        if name.is_empty() {
            return;
        }

        // A namespace reset happens before Tailwind's `default` precedence
        // check. It removes defaults regardless of which block asks for it.
        if name == "--*" {
            if value == "initial" {
                self.reset_theme("--");
            }
            // A wildcard with any other value is invalid in Tailwind.
            return;
        }
        if let Some(reference) = name.strip_suffix("-*") {
            if value == "initial" {
                self.reset_theme(reference);
            }
            // A wildcard with any other value is invalid in Tailwind.
            return;
        }

        // `@theme default` never overrides a value declared outside a default
        // block, regardless of source order. A later default block does
        // replace an earlier default one.
        if is_default
            && self.theme_variables.contains_key(name)
            && !self.default_theme_variables.contains(name)
        {
            return;
        }

        if value == "initial" {
            self.remove_theme_variable(name);
            return;
        }

        self.theme_variables.insert(name.into(), value.into());
        self.removed_theme_variables.remove(name);
        if is_default {
            self.default_theme_variables.insert(name.into());
        } else {
            self.default_theme_variables.remove(name);
        }

        let Some((namespace, key)) = theme_key(name) else {
            return;
        };
        let values = self.theme.entry(namespace).or_default();
        values.values.insert(key.into(), value.into());
        values.removed.remove(key);
        if is_default {
            values.defaults.insert(key.into());
        } else {
            values.defaults.remove(key);
        }
    }

    fn remove_theme_variable(&mut self, name: &str) {
        self.theme_variables.remove(name);
        self.default_theme_variables.remove(name);
        self.removed_theme_variables.insert(name.into());
        let Some((namespace, key)) = theme_key(name) else {
            return;
        };
        let values = self.theme.entry(namespace).or_default();
        values.values.remove(key);
        values.defaults.remove(key);
        values.removed.insert(key.into());
    }

    /// Records a reset such as `--color-*: initial`, where `reference` is the
    /// part before `-*` (`--color`). `--*: initial` (reference `--`) resets
    /// every namespace.
    pub fn reset_theme(&mut self, reference: &str) {
        let reference = reference.trim_end_matches("-*");
        let Some(name) = reference.strip_prefix("--") else {
            return;
        };
        if name.is_empty() {
            self.theme_variables.clear();
            self.default_theme_variables.clear();
            self.removed_theme_variables.clear();
            for namespace in ThemeNamespace::ALL {
                self.reset_namespace(namespace);
            }
            return;
        }

        // Reset the raw variables as well, so sub-properties such as
        // `--text-lg--line-height` don't survive a namespace reset. Sibling
        // namespaces that share a prefix (`--text-shadow`, `--font-weight`,
        // `--inset-shadow`, …) keep their values, matching Tailwind's
        // `clearNamespace`.
        self.theme_variables
            .retain(|variable, _| !matches_theme_reset(variable, reference));
        self.removed_theme_variables
            .retain(|variable| !matches_theme_reset(variable, reference));
        self.default_theme_variables
            .retain(|variable| self.theme_variables.contains_key(variable));

        if let Some(namespace) = ThemeNamespace::from_css_name(name) {
            self.reset_namespace(namespace);
        }
    }

    fn reset_namespace(&mut self, namespace: ThemeNamespace) {
        let values = self.theme.entry(namespace).or_default();
        values.reset = true;
        values.values.clear();
        values.defaults.clear();
        values.removed.clear();
    }

    /// Records a static utility declared with `@utility`, given the property
    /// names of its declarations and their count. `declared` holds the
    /// property names, custom properties included, of a rule that holds only
    /// plain declarations, and is `None` for any other rule.
    pub fn add_utility<'a>(
        &mut self,
        name: &str,
        properties: impl IntoIterator<Item = &'a str>,
        declaration_count: usize,
        declared: Option<&[&str]>,
    ) {
        let mut signature: Vec<u16> = properties
            .into_iter()
            .filter_map(|property| PROPERTY_INDEX.get(property).copied())
            .collect();
        signature.sort_unstable();
        signature.dedup();
        self.utilities.insert(
            name.into(),
            CustomUtility {
                signature: signature.into_boxed_slice(),
                count: u8::try_from(declaration_count).unwrap_or(u8::MAX),
                // Tailwind compiles every declaration of a name, so the
                // properties of one don't describe the class.
                properties: if self.utilities.contains_key(name) {
                    None
                } else {
                    declared.and_then(|names| declared_properties(names.iter().copied()))
                },
            },
        );
    }

    /// Records a variant declared with `@custom-variant`.
    pub fn add_variant(&mut self, name: &str) {
        let index = u16::try_from(self.variants.len()).unwrap_or(u16::MAX);
        self.variants.entry(name.into()).or_insert(index);
    }

    fn add_utility_definition(&mut self, utility: &UtilityDefinition) {
        let name = utility.name.trim();
        if name.is_empty() {
            return;
        }
        let parsed = ParsedUtilityBody::from_definition(utility);

        if let Some(root) = name.strip_suffix("-*") {
            if root.is_empty() {
                return;
            }
            self.functional_roots
                .insert(root.strip_prefix('-').unwrap_or(root).into());
            let declarations = parsed
                .declarations
                .iter()
                .map(|declaration| CustomDeclaration {
                    name: declaration.name.as_str().into(),
                    property: PROPERTY_INDEX.get(declaration.name.as_str()).copied(),
                    functions: parse_value_functions(&declaration.value),
                })
                .collect();
            self.functional_utilities
                .entry(root.into())
                .or_default()
                .push(CustomFunctionalUtility {
                    declarations,
                    has_only_declarations: parsed.has_only_declarations,
                });
            return;
        }

        // A `*` that isn't the functional `-*` suffix is invalid.
        if name.contains('*') {
            return;
        }

        let names: Vec<&str> = parsed
            .declarations
            .iter()
            .map(|declaration| declaration.name.as_str())
            .collect();
        let declared = parsed.has_only_declarations.then_some(names.clone());
        self.add_utility(
            name,
            names.iter().copied(),
            parsed.declarations.len(),
            declared.as_deref(),
        );
    }

    fn rebuild_base_names(&mut self) {
        let mut names: Vec<&str> = self
            .functional_roots
            .iter()
            .map(AsRef::as_ref)
            .filter(|name| name.contains('-'))
            .collect();
        if names.is_empty() {
            self.base_names = None;
            return;
        }
        // Sorted so that equal stylesheets build equal stores.
        names.sort_unstable();
        let mut all = names;
        all.extend_from_slice(BASENAMES_WITH_DASHES);
        self.base_names = Some(BaseNameStore::new(&all));
    }

    /// Whether `key` is a value of the theme `namespace`.
    pub(super) fn has_theme_key(&self, namespace: ThemeNamespace, key: &str) -> bool {
        match self.theme_lookup(namespace, key) {
            ThemeLookup::Defined(_) => true,
            ThemeLookup::Removed => false,
            ThemeLookup::Default => namespace.keys().contains(key),
        }
    }

    pub(super) fn theme_lookup(&self, namespace: ThemeNamespace, key: &str) -> ThemeLookup<'_> {
        let Some(values) = self.theme.get(&namespace) else {
            return ThemeLookup::Default;
        };
        match values.values.get(key) {
            Some(value) => ThemeLookup::Defined(value),
            None if values.reset || values.removed.contains(key) => ThemeLookup::Removed,
            None => ThemeLookup::Default,
        }
    }

    /// The colors the stylesheet defines, with their values, such as `brand`
    /// and `#00f` for `--color-brand: #00f`. The order is unspecified.
    pub fn stylesheet_colors(&self) -> impl Iterator<Item = (&str, &str)> {
        self.theme
            .get(&ThemeNamespace::Color)
            .into_iter()
            .flat_map(|colors| &colors.values)
            .map(|(name, value)| (name.as_ref(), value.as_ref()))
    }

    /// The value the stylesheet gives the color `name`, such as `#00f` for
    /// `brand` with `--color-brand: #00f`.
    pub fn stylesheet_color(&self, name: &str) -> Option<&str> {
        self.theme
            .get(&ThemeNamespace::Color)?
            .values
            .get(name)
            .map(AsRef::as_ref)
    }

    pub(super) fn utility(&self, name: &str) -> Option<&CustomUtility> {
        self.utilities.get(name)
    }

    /// The definitions of the functional utility `name`, such as `tab` for
    /// `@utility tab-*`.
    pub(super) fn functional_utility(&self, name: &str) -> &[CustomFunctionalUtility] {
        self.functional_utilities
            .get(name)
            .map_or(&[], |definitions| definitions.as_slice())
    }

    pub(super) fn has_functional_utilities(&self) -> bool {
        !self.functional_utilities.is_empty()
    }

    /// Whether a functional utility, negative or not, has the root `name`,
    /// such as `zoom-in` for `@utility -zoom-in-*`.
    pub(super) fn is_functional_root(&self, name: &str) -> bool {
        self.functional_roots.contains(name)
    }

    /// Whether the theme namespace `reference`, such as `--color` or
    /// `--percentage`, has the key `key`.
    pub(super) fn has_theme_value(&self, reference: &str, key: &str) -> bool {
        let reference = normalize_theme_reference(reference);
        if let Some(namespace) = reference
            .strip_prefix("--")
            .and_then(ThemeNamespace::from_css_name)
        {
            return self.has_theme_key(namespace, key);
        }
        let mut name = String::with_capacity(reference.len() + 1 + key.len());
        name.push_str(reference);
        name.push('-');
        name.push_str(key);
        self.theme_variables.contains_key(name.as_str())
    }

    /// Whether the theme pairs `key` of `namespace` with a value for
    /// `property`, as `--text-lg--line-height` does for `line-height`. A
    /// utility that takes `key` sets `property` too.
    pub(super) fn theme_pairs(&self, namespace: ThemeNamespace, key: &str, property: &str) -> bool {
        if !self.theme_variables.is_empty() {
            let name = format!("--{}-{key}--{property}", namespace.css_name());
            if self.theme_variables.contains_key(name.as_str()) {
                return true;
            }
        }
        // The default theme only pairs its font sizes, each with a line
        // height.
        namespace == ThemeNamespace::Text
            && property == "line-height"
            && namespace.keys().contains(key)
            && !self
                .theme
                .get(&namespace)
                .is_some_and(|values| values.reset)
    }

    pub(super) fn has_utilities(&self) -> bool {
        !self.utilities.is_empty()
    }

    /// The declaration index of a custom variant.
    pub(super) fn variant(&self, name: &str) -> Option<u16> {
        self.variants.get(name).copied()
    }

    /// Options for parsing class strings, aware of the stylesheet's utility
    /// roots.
    pub fn parser_options(&self) -> TailwindParserOptions<'_> {
        match &self.base_names {
            Some(base_names) => TailwindParserOptions::with_base_names(base_names),
            None => TailwindParserOptions::default(),
        }
    }
}

/// The property names a utility declared with `@utility` sets, in ascending
/// order, given those of its declarations. Tailwind compiles a rule that holds
/// only plain declarations to exactly these, outside any selector or at-rule.
///
/// Returns `None` when the utility sets no property, or sets one more than
/// once: Tailwind-based tools compare the declarations themselves, so a set of
/// names can't stand in for them.
pub(super) fn declared_properties<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> Option<Arc<[Box<str>]>> {
    let mut names: Vec<Box<str>> = names.into_iter().map(Box::from).collect();
    names.sort_unstable();
    let len = names.len();
    names.dedup();
    (len > 0 && names.len() == len).then(|| names.into())
}

fn is_default_theme_variable(variable: &ThemeVariable) -> bool {
    variable
        .options
        .iter()
        .any(|option| option.trim().eq_ignore_ascii_case("default"))
}

fn normalize_prefix(prefix: Option<&str>, version: Option<u32>) -> Option<String> {
    let prefix = prefix?.trim();
    if prefix.is_empty() {
        return None;
    }
    // v4 `prefix(tw)` is a lowercase identifier the engine joins with `:`.
    // v3 prefixes are raw strings, conventionally `tw-` or `tw_`.
    if version == Some(3) {
        return prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            .then(|| prefix.to_owned());
    }
    prefix
        .bytes()
        .all(|byte| byte.is_ascii_lowercase())
        .then(|| prefix.to_owned())
}

fn normalize_theme_reference(reference: &str) -> &str {
    reference.split("-*").next().unwrap_or(reference)
}

/// Splits a theme variable name into its namespace and key:
/// `--color-brand-500` is key `brand-500` of the color namespace. Returns
/// `None` for variables outside the known namespaces and for sub-properties
/// such as `--text-lg--line-height`.
fn theme_key(name: &str) -> Option<(ThemeNamespace, &str)> {
    let name = name.strip_prefix("--")?;
    // Namespaces such as `text` and `text-shadow` share a prefix, so the
    // longest match wins.
    let (namespace, key) = ThemeNamespace::ALL
        .iter()
        .filter_map(|&namespace| {
            let key = name.strip_prefix(namespace.css_name())?.strip_prefix('-')?;
            Some((namespace, key))
        })
        .max_by_key(|(namespace, _)| namespace.css_name().len())?;
    (!key.is_empty() && !key.contains("--")).then_some((namespace, key))
}

/// The sibling theme namespaces Tailwind keeps when a shared prefix is reset.
/// `--font-*: initial` must not remove `--font-weight-*`, for example.
fn ignored_by_theme_reset(namespace: &str) -> &'static [&'static str] {
    match namespace {
        "--font" => &["--font-weight", "--font-size"],
        "--inset" => &["--inset-shadow", "--inset-ring"],
        "--text" => &[
            "--text-color",
            "--text-decoration-color",
            "--text-decoration-thickness",
            "--text-indent",
            "--text-shadow",
            "--text-underline-offset",
        ],
        "--grid-column" => &["--grid-column-start", "--grid-column-end"],
        "--grid-row" => &["--grid-row-start", "--grid-row-end"],
        _ => &[],
    }
}

fn matches_theme_reset(variable: &str, reference: &str) -> bool {
    if variable == reference {
        return true;
    }
    let Some(rest) = variable.strip_prefix(reference) else {
        return false;
    };
    if !rest.starts_with('-') {
        return false;
    }
    !ignored_by_theme_reset(reference)
        .iter()
        .any(|ignored| variable == *ignored || variable.starts_with(&format!("{ignored}-")))
}

/// A declaration scanned from an `@utility` body.
struct ParsedDeclaration {
    name: String,
    value: String,
}

/// The declarations and shape of an `@utility` body.
struct ParsedUtilityBody {
    declarations: Vec<ParsedDeclaration>,
    has_only_declarations: bool,
}

impl ParsedUtilityBody {
    fn from_definition(utility: &UtilityDefinition) -> Self {
        let cleaned = strip_css_comments(&utility.body);
        let body = strip_outer_braces(cleaned.trim());

        let mut declarations = Vec::new();
        let mut has_only_declarations = true;
        if !body.is_empty() {
            let mut position = 0;
            scan_utility_block(
                body,
                &mut position,
                &mut declarations,
                &mut has_only_declarations,
            );
        }

        // The discovery layer also exposes the plain declarations directly,
        // which keeps the design system useful when only that list is filled.
        if declarations.is_empty() && !utility.declarations.is_empty() {
            declarations = utility
                .declarations
                .iter()
                .map(|(name, value)| ParsedDeclaration {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect();
        }

        Self {
            declarations,
            has_only_declarations,
        }
    }
}

fn strip_outer_braces(body: &str) -> &str {
    if body.starts_with('{') && body.ends_with('}') && body.len() >= 2 {
        body[1..body.len() - 1].trim()
    } else {
        body
    }
}

/// Strip `/* … */` CSS comments. Used for values (a comment is not part of a
/// value) and for `@utility` bodies.
pub(super) fn strip_css_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut copied = 0;
    let mut index = 0;
    let mut quote = 0u8;
    let mut escaped = false;

    while index < bytes.len() {
        let byte = bytes[index];
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == quote {
                quote = 0;
            }
            index += 1;
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            quote = byte;
            index += 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            output.push_str(&input[copied..index]);
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            copied = index;
            continue;
        }
        index += 1;
    }
    output.push_str(&input[copied..]);
    output
}

fn scan_utility_block(
    input: &str,
    position: &mut usize,
    declarations: &mut Vec<ParsedDeclaration>,
    has_only_declarations: &mut bool,
) {
    let bytes = input.as_bytes();
    while *position < bytes.len() {
        while *position < bytes.len() && bytes[*position].is_ascii_whitespace() {
            *position += 1;
        }
        if *position >= bytes.len() {
            return;
        }
        if bytes[*position] == b'}' {
            *position += 1;
            return;
        }

        let start = *position;
        let mut index = start;
        let mut parentheses = 0usize;
        let mut brackets = 0usize;
        let mut quote = 0u8;
        let mut escaped = false;
        let mut terminator = None;

        while index < bytes.len() {
            let byte = bytes[index];
            if quote != 0 {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == quote {
                    quote = 0;
                }
                index += 1;
                continue;
            }
            match byte {
                b'"' | b'\'' => quote = byte,
                b'\\' => {
                    index = (index + 2).min(bytes.len());
                    continue;
                }
                b'(' => parentheses += 1,
                b')' => parentheses = parentheses.saturating_sub(1),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b';' if parentheses == 0 && brackets == 0 => {
                    terminator = Some((index, b';'));
                    break;
                }
                b'{' if parentheses == 0 && brackets == 0 => {
                    terminator = Some((index, b'{'));
                    break;
                }
                b'}' if parentheses == 0 && brackets == 0 => {
                    terminator = Some((index, b'}'));
                    break;
                }
                _ => {}
            }
            index += 1;
        }

        let end = terminator.map_or(bytes.len(), |(index, _)| index);
        let statement = input[start..end].trim();

        match terminator.map(|(_, byte)| byte) {
            Some(b'{') => {
                // A nested rule or block at-rule. Its declarations still
                // participate in the utility's property signature, but the
                // rule no longer consists only of top-level declarations.
                *has_only_declarations = false;
                *position = end + 1;
                scan_utility_block(input, position, declarations, has_only_declarations);
            }
            Some(b';') => {
                push_utility_statement(statement, declarations, has_only_declarations);
                *position = end + 1;
            }
            Some(b'}') => {
                push_utility_statement(statement, declarations, has_only_declarations);
                *position = end + 1;
                return;
            }
            _ => {
                push_utility_statement(statement, declarations, has_only_declarations);
                *position = bytes.len();
                return;
            }
        }
    }
}

fn push_utility_statement(
    statement: &str,
    declarations: &mut Vec<ParsedDeclaration>,
    has_only_declarations: &mut bool,
) {
    if statement.is_empty() {
        return;
    }
    if statement.starts_with('@') {
        // `@apply`, `@media`, `@supports`, and other nested at-rules are not
        // executed by the native engine.
        *has_only_declarations = false;
        return;
    }
    let Some(colon) = find_top_level_colon(statement) else {
        *has_only_declarations = false;
        return;
    };
    let name = statement[..colon].trim();
    if name.is_empty() || name.starts_with('@') {
        *has_only_declarations = false;
        return;
    }
    declarations.push(ParsedDeclaration {
        name: name.to_owned(),
        value: statement[colon + 1..].trim().to_owned(),
    });
}

fn find_top_level_colon(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    let mut quote = 0u8;
    let mut escaped = false;
    let mut index = 0;

    while index < bytes.len() {
        let byte = bytes[index];
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == quote {
                quote = 0;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = byte,
            b'\\' => {
                index = (index + 2).min(bytes.len());
                continue;
            }
            b'(' => parentheses += 1,
            b')' => parentheses = parentheses.saturating_sub(1),
            b'[' => brackets += 1,
            b']' => brackets = brackets.saturating_sub(1),
            b':' if parentheses == 0 && brackets == 0 => return Some(index),
            _ => {}
        }
        index += 1;
    }
    None
}

fn parse_value_functions(value: &str) -> Box<[ValueFunction]> {
    let bytes = value.as_bytes();
    let mut functions = Vec::new();
    let mut index = 0;
    let mut quote = 0u8;
    let mut escaped = false;

    while index < bytes.len() {
        let byte = bytes[index];
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == quote {
                quote = 0;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => {
                quote = byte;
                index += 1;
                continue;
            }
            b'\\' => {
                index = (index + 2).min(bytes.len());
                continue;
            }
            _ => {}
        }

        let name = if value[index..].starts_with("--modifier") {
            Some(true)
        } else if value[index..].starts_with("--value") {
            Some(false)
        } else {
            None
        };
        let Some(is_modifier) = name else {
            index += 1;
            continue;
        };
        if index > 0 && is_name_byte(bytes[index - 1]) {
            index += 1;
            continue;
        }

        let name_end = index
            + if is_modifier {
                "--modifier".len()
            } else {
                "--value".len()
            };
        let mut open = name_end;
        while open < bytes.len() && bytes[open].is_ascii_whitespace() {
            open += 1;
        }
        if open >= bytes.len() || bytes[open] != b'(' {
            index = name_end;
            continue;
        }
        let Some((end, arguments)) = take_parenthesized(value, open) else {
            index = name_end;
            continue;
        };
        functions.push(ValueFunction {
            is_modifier,
            arguments: parse_value_arguments(arguments),
        });
        index = end;
    }

    functions.into_boxed_slice()
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn take_parenthesized(input: &str, open: usize) -> Option<(usize, &str)> {
    let bytes = input.as_bytes();
    let mut depth = 0usize;
    let mut quote = 0u8;
    let mut escaped = false;
    let mut index = open;

    while index < bytes.len() {
        let byte = bytes[index];
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == quote {
                quote = 0;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = byte,
            b'\\' => {
                index = (index + 2).min(bytes.len());
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((index + 1, &input[open + 1..index]));
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn parse_value_arguments(arguments: &str) -> Box<[ValueArgument]> {
    split_arguments(arguments)
        .into_iter()
        .filter_map(parse_value_argument)
        .collect()
}

fn split_arguments(arguments: &str) -> Vec<&str> {
    let bytes = arguments.as_bytes();
    let mut result = Vec::new();
    let mut start = 0;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    let mut quote = 0u8;
    let mut escaped = false;
    let mut index = 0;

    while index < bytes.len() {
        let byte = bytes[index];
        if quote != 0 {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == quote {
                quote = 0;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = byte,
            b'\\' => {
                index = (index + 2).min(bytes.len());
                continue;
            }
            b'(' => parentheses += 1,
            b')' => parentheses = parentheses.saturating_sub(1),
            b'[' => brackets += 1,
            b']' => brackets = brackets.saturating_sub(1),
            b',' if parentheses == 0 && brackets == 0 => {
                result.push(&arguments[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    result.push(&arguments[start..]);
    result
}

fn parse_value_argument(raw: &str) -> Option<ValueArgument> {
    let argument = raw.trim();
    if argument.is_empty() || argument.starts_with("--default(") {
        return None;
    }

    if let Some(literal) = strip_quotes(argument) {
        return Some(ValueArgument::Literal(literal.into()));
    }

    // Tailwind normalizes whitespace inside theme references and arbitrary
    // values before matching them.
    let compact: String = if argument.starts_with("--") || argument.starts_with('[') {
        argument
            .chars()
            .filter(|character| !character.is_ascii_whitespace())
            .collect()
    } else {
        argument.to_owned()
    };
    let argument = compact.replace("\\*", "*");
    let argument = argument.as_str();

    if let Some(inner) = argument
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
    {
        return Some(if inner == "*" {
            ValueArgument::AnyArbitrary
        } else {
            ValueArgument::Arbitrary(CssDataType::from_name(inner))
        });
    }

    if argument.starts_with("--") {
        let reference = normalize_theme_reference(argument);
        return Some(ValueArgument::Theme(reference.into()));
    }

    Some(ValueArgument::Bare(match argument {
        "integer" => BareValueType::Integer,
        "number" => BareValueType::Number,
        "percentage" => BareValueType::Percentage,
        "ratio" => BareValueType::Ratio,
        _ => return None,
    }))
}

fn strip_quotes(value: &str) -> Option<&str> {
    let bytes = value.as_bytes();
    let quote = *bytes.first()?;
    if !matches!(quote, b'"' | b'\'') || bytes.last() != Some(&quote) || bytes.len() < 2 {
        return None;
    }
    Some(&value[1..value.len() - 1])
}

#[cfg(test)]
#[path = "design_system_tests.rs"]
mod tests;
