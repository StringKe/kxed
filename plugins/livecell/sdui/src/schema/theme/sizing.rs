//! 控件尺寸与视觉变体。两者都只决定几何与描边，不决定颜色，
//! 颜色一律由 `Color` 的语义 class 提供。

use crate::HtmlAttributes;

/// 全部组件共用的四档尺寸，默认 `Md`。对照 Mantine：`Sm` 是 Mantine `xs`，`Md` 是 Mantine 默认 `sm`，`Lg` 是 Mantine `md`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
}

impl Size {
    /// 尺寸写在 `data-kxed-size` 上，组件 CSS 按它给 `--kxed-*-height` 等组件层变量赋值。
    pub const DATA: &'static str = "kxed-size";

    pub const fn name(self) -> &'static str {
        match self {
            Self::Xs => "xs",
            Self::Sm => "sm",
            Self::Md => "md",
            Self::Lg => "lg",
        }
    }

    /// `data-kxed-size` 的取值；默认档 `Md` 不写属性，没有属性的元素就是 md。
    pub const fn data_value(self) -> Option<&'static str> {
        match self {
            Self::Md => None,
            other => Some(other.name()),
        }
    }

    pub fn apply(self, attributes: HtmlAttributes) -> HtmlAttributes {
        match self.data_value() {
            Some(value) => attributes.data(Self::DATA, value),
            None => attributes,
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
