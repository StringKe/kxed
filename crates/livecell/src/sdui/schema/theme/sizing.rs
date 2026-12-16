//! 控件尺寸与按钮变体。尺寸只决定几何；变体决定颜色怎么用（实心、浅底、描边等），具体颜色由 `Color` 的语义 class 提供。

use crate::sdui::{AttrBag, AttrBagExt};

/// 全部组件共用的五档尺寸 `Xs` 到 `Xl`，默认 `Sm`；按钮与输入控件高度依次是 30/36/42/50/60px。
/// `Compact*` 只有按钮识别：同档字号、更矮更窄，用在表格行内这类紧凑位置。
/// 已知限制：`Lg`、`Xl` 目前只有按钮与输入控件有专属几何，其余组件回落到 `Md`，各组件对齐 Mantine 时补齐。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    Xs,
    #[default]
    Sm,
    Md,
    Lg,
    Xl,
    CompactXs,
    CompactSm,
    CompactMd,
    CompactLg,
    CompactXl,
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
            Self::Xl => "xl",
            Self::CompactXs => "compact-xs",
            Self::CompactSm => "compact-sm",
            Self::CompactMd => "compact-md",
            Self::CompactLg => "compact-lg",
            Self::CompactXl => "compact-xl",
        }
    }

    /// `data-kxed-size` 的取值；默认档 `Sm` 不写属性，没有属性的元素就是 sm。
    pub const fn data_value(self) -> Option<&'static str> {
        match self {
            Self::Sm => None,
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
    /// 表格行内动作：紧凑 subtle，颜色照调用方。
    pub const TABLE_ROW: Self = Self {
        variant: Variant::Subtle,
        size: Size::CompactXs,
    };
    /// 页头动作区：中性按钮，页面主入口显式写 `Filled`。
    pub const PAGE_HEADER: Self = Self {
        variant: Variant::Default,
        size: Size::Sm,
    };
}
