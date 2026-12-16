//! 控件尺寸与按钮变体。尺寸只决定几何；变体决定颜色怎么用（实心、浅底、描边等），具体颜色由 `Color` 的语义 class 提供。

use crate::sdui::{AttrBag, AttrBagExt};

/// 全部组件共用的四档尺寸，默认 `Md`。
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

    pub fn apply(self, attributes: AttrBag) -> AttrBag {
        match self.data_value() {
            Some(value) => attributes.data(Self::DATA, value),
            None => attributes,
        }
    }
}

/// 按钮变体，与 Mantine Button 的 variant 同名同义（不含 gradient），默认 `Filled`。`Default` 是中性按钮，颜色不参与；其余变体按 `Color` 取色。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Variant {
    Default,
    #[default]
    Filled,
    Light,
    Outline,
    Subtle,
    Transparent,
    White,
}

impl Variant {
    pub const fn class(self) -> &'static str {
        match self {
            Self::Default => "kxed-button-default",
            Self::Filled => "kxed-button-filled",
            Self::Light => "kxed-button-light",
            Self::Outline => "kxed-button-outline",
            Self::Subtle => "kxed-button-subtle",
            Self::Transparent => "kxed-button-transparent",
            Self::White => "kxed-button-white",
        }
    }
}

/// 位置给的按钮默认：渲染某个位置的容器经 `ClosureCtx::at_position` 写入，位置上直接摆放的按钮类控件没写变体或尺寸时取它，显式写的总是优先。浮层面板与菜单项不在这个位置上，渲染时清掉。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionDefault {
    pub variant: Variant,
    pub size: Size,
}

impl PositionDefault {
    /// 表格行内动作：小号 subtle，颜色照调用方。
    pub const TABLE_ROW: Self = Self {
        variant: Variant::Subtle,
        size: Size::Sm,
    };
    /// 页头动作区：中性按钮，页面主入口显式写 `Filled`。
    pub const PAGE_HEADER: Self = Self {
        variant: Variant::Default,
        size: Size::Md,
    };
}
