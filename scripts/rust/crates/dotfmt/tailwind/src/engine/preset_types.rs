
use super::preset::{
    THEME_KEYS_ANIMATE, THEME_KEYS_ASPECT, THEME_KEYS_BACKGROUND_IMAGE, THEME_KEYS_BLUR,
    THEME_KEYS_BREAKPOINT, THEME_KEYS_COLOR, THEME_KEYS_CONTAINER, THEME_KEYS_DROP_SHADOW,
    THEME_KEYS_EASE, THEME_KEYS_FONT, THEME_KEYS_FONT_WEIGHT, THEME_KEYS_GRID_TEMPLATE_COLUMNS,
    THEME_KEYS_GRID_TEMPLATE_ROWS, THEME_KEYS_INSET_SHADOW, THEME_KEYS_LEADING,
    THEME_KEYS_PERSPECTIVE, THEME_KEYS_RADIUS, THEME_KEYS_SHADOW, THEME_KEYS_SPACING,
    THEME_KEYS_TEXT, THEME_KEYS_TEXT_SHADOW, THEME_KEYS_TRACKING,
};

#[derive(Copy, Clone, PartialEq, Eq)]
#[repr(u8)]
pub enum NamedValueType {
    Integer,
    Multiplier,
    Percentage,
    Ratio,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CssDataType {
    Color,
    Length,
    Percentage,
    Number,
    Integer,
    Ratio,
    Angle,
    Url,
    Position,
    BgSize,
    LineWidth,
    Image,
    FamilyName,
    GenericName,
    AbsoluteSize,
    RelativeSize,
    Vector,
}

impl CssDataType {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "color" => Self::Color,
            "length" => Self::Length,
            "percentage" => Self::Percentage,
            "number" => Self::Number,
            "integer" => Self::Integer,
            "ratio" => Self::Ratio,
            "angle" => Self::Angle,
            "url" => Self::Url,
            "position" => Self::Position,
            "bg-size" => Self::BgSize,
            "line-width" => Self::LineWidth,
            "image" => Self::Image,
            "family-name" => Self::FamilyName,
            "generic-name" => Self::GenericName,
            "absolute-size" => Self::AbsoluteSize,
            "relative-size" => Self::RelativeSize,
            "vector" => Self::Vector,
            _ => return None,
        })
    }
}

#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq)]
#[repr(u8)]
pub enum ThemeNamespace {
    Color,
    Spacing,
    Text,
    TextShadow,
    Font,
    FontWeight,
    Leading,
    Tracking,
    Breakpoint,
    Container,
    Radius,
    Shadow,
    InsetShadow,
    DropShadow,
    Blur,
    Perspective,
    Aspect,
    Ease,
    Animate,
    BackgroundImage,
    GridTemplateColumns,
    GridTemplateRows,
}

impl ThemeNamespace {
    pub const ALL: [Self; 22] = [
        Self::Color,
        Self::Spacing,
        Self::Text,
        Self::TextShadow,
        Self::Font,
        Self::FontWeight,
        Self::Leading,
        Self::Tracking,
        Self::Breakpoint,
        Self::Container,
        Self::Radius,
        Self::Shadow,
        Self::InsetShadow,
        Self::DropShadow,
        Self::Blur,
        Self::Perspective,
        Self::Aspect,
        Self::Ease,
        Self::Animate,
        Self::BackgroundImage,
        Self::GridTemplateColumns,
        Self::GridTemplateRows,
    ];

    pub fn css_name(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Spacing => "spacing",
            Self::Text => "text",
            Self::TextShadow => "text-shadow",
            Self::Font => "font",
            Self::FontWeight => "font-weight",
            Self::Leading => "leading",
            Self::Tracking => "tracking",
            Self::Breakpoint => "breakpoint",
            Self::Container => "container",
            Self::Radius => "radius",
            Self::Shadow => "shadow",
            Self::InsetShadow => "inset-shadow",
            Self::DropShadow => "drop-shadow",
            Self::Blur => "blur",
            Self::Perspective => "perspective",
            Self::Aspect => "aspect",
            Self::Ease => "ease",
            Self::Animate => "animate",
            Self::BackgroundImage => "background-image",
            Self::GridTemplateColumns => "grid-template-columns",
            Self::GridTemplateRows => "grid-template-rows",
        }
    }

    pub fn from_css_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|namespace| namespace.css_name() == name)
    }

    pub fn keys(self) -> &'static phf::Set<&'static str> {
        match self {
            Self::Color => &THEME_KEYS_COLOR,
            Self::Spacing => &THEME_KEYS_SPACING,
            Self::Text => &THEME_KEYS_TEXT,
            Self::TextShadow => &THEME_KEYS_TEXT_SHADOW,
            Self::Font => &THEME_KEYS_FONT,
            Self::FontWeight => &THEME_KEYS_FONT_WEIGHT,
            Self::Leading => &THEME_KEYS_LEADING,
            Self::Tracking => &THEME_KEYS_TRACKING,
            Self::Breakpoint => &THEME_KEYS_BREAKPOINT,
            Self::Container => &THEME_KEYS_CONTAINER,
            Self::Radius => &THEME_KEYS_RADIUS,
            Self::Shadow => &THEME_KEYS_SHADOW,
            Self::InsetShadow => &THEME_KEYS_INSET_SHADOW,
            Self::DropShadow => &THEME_KEYS_DROP_SHADOW,
            Self::Blur => &THEME_KEYS_BLUR,
            Self::Perspective => &THEME_KEYS_PERSPECTIVE,
            Self::Aspect => &THEME_KEYS_ASPECT,
            Self::Ease => &THEME_KEYS_EASE,
            Self::Animate => &THEME_KEYS_ANIMATE,
            Self::BackgroundImage => &THEME_KEYS_BACKGROUND_IMAGE,
            Self::GridTemplateColumns => &THEME_KEYS_GRID_TEMPLATE_COLUMNS,
            Self::GridTemplateRows => &THEME_KEYS_GRID_TEMPLATE_ROWS,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VariantKind {
    Static,
    Functional,
    Compound,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VariantCompare {
    Default,
    BreakpointAsc,
    BreakpointDesc,
    ContainerAsc,
    ContainerDesc,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VariantEntry {
    pub kind: VariantKind,
    pub order: u16,
    pub compare: VariantCompare,
    pub compounds: u8,
    pub compounds_with: u8,
}

#[derive(Copy, Clone)]
pub struct UtilityEntry {
    pub sig: u16,
    pub count: u8,
    pub has_negative: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ModifierKind {
    None,
    Opacity,
    LineHeight,
}

#[derive(Copy, Clone)]
pub enum NamedBranch {
    Theme(ThemeNamespace, ModifierKind, u16, u8),
    Keyword(u16, ModifierKind, u16, u8),
    Typed(NamedValueType, ModifierKind, u16, u8),
}

#[derive(Copy, Clone)]
pub enum ArbitraryBranch {
    Typed(CssDataType, ModifierKind, u16, u8),
    Fallback(ModifierKind, u16, u8),
}

#[derive(Copy, Clone)]
pub struct FunctionalEntry {
    pub named_branches: &'static [NamedBranch],
    pub arbitrary_branches: &'static [ArbitraryBranch],
    pub bare: Option<(u16, u8)>,
    pub bare_opacity: Option<(u16, u8)>,
    pub bare_name: Option<(u16, u8)>,
    pub negative: Option<Negative>,
}

#[derive(Copy, Clone)]
pub enum Negative {
    SameBranches,
    Distinct {
        named_branches: &'static [NamedBranch],
        arbitrary_branches: &'static [ArbitraryBranch],
    },
}

#[cfg(test)]
mod tests {
    use color::parse_color;

    use super::super::preset::THEME_COLOR_VALUES;
    use super::*;

    #[test]
    fn theme_color_values_match_parse_color() {
        assert_eq!(THEME_COLOR_VALUES.len(), THEME_KEYS_COLOR.len());
        for (key, source) in [
            ("red-500", "oklch(63.7% 0.237 25.331)"),
            ("neutral-950", "oklch(14.5% 0 none)"),
            ("black", "#000"),
        ] {
            let generated = THEME_COLOR_VALUES.get(key).unwrap();
            let parsed = parse_color(source).unwrap();
            assert_eq!(generated.cs, parsed.cs, "{key}");
            assert_eq!(generated.flags.missing(), parsed.flags.missing(), "{key}");
            assert_eq!(generated.components, parsed.components, "{key}");
        }
    }
}
