//! 控件尺寸与视觉变体。两者都只决定几何与描边，不决定颜色，
//! 颜色一律由 `Color` 的语义 class 提供。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub const fn class(self) -> &'static str {
        match self {
            Self::Small => "kxed-button-sm",
            Self::Medium => "kxed-button-md",
            Self::Large => "kxed-button-lg",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Filled,
    Outlined,
    Ghost,
    Light,
}

impl Variant {
    pub const fn class(self) -> Option<&'static str> {
        match self {
            Self::Filled => None,
            Self::Outlined => Some("kxed-button-outlined"),
            Self::Ghost => Some("kxed-button-ghost"),
            Self::Light => Some("kxed-button-light"),
        }
    }
}
