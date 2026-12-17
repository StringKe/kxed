//! 控件尺寸与按钮变体。尺寸只决定几何；变体决定颜色怎么用（实心、浅底、描边等），具体颜色由 `Color` 的语义 class 提供。

use crate::sdui::{AttrBag, AttrBagExt};

/// 组件尺寸，档名与 Mantine 相同。默认 `Sm`，各组件按自己的几何解释同一档：`Xs` 到 `Xl` 全部组件认，按钮与输入控件高 30/36/42/50/60px，ActionIcon 与关闭键边长 18/22/28/34/44px。已知限制：`Lg`、`Xl` 目前只有按钮、输入控件、ActionIcon、关闭键、Checkbox、Radio 与 Switch 有专属几何，其余组件回落到 `Md`，各组件对齐 Mantine 时补齐。
/// - `CompactXs` 到 `CompactXl`：只有 Button 认（高 22/26/30/34/40px），表格行内这类紧凑位置用；ActionIcon 与关闭键取同名常规档，其余组件当默认档。
/// - `InputXs` 到 `InputXl`：只有 ActionIcon 认（边长 30/36/42/50/60px，与同名按钮、输入等高）；关闭键取同名常规档，其余组件当默认档。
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
    InputXs,
    InputSm,
    InputMd,
    InputLg,
    InputXl,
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
            Self::InputXs => "input-xs",
            Self::InputSm => "input-sm",
            Self::InputMd => "input-md",
            Self::InputLg => "input-lg",
            Self::InputXl => "input-xl",
        }
    }

    /// 同名的常规档：`Compact*` 与 `Input*` 去掉前缀，常规档原样返回。
    pub const fn regular(self) -> Self {
        match self {
            Self::CompactXs | Self::InputXs => Self::Xs,
            Self::CompactSm | Self::InputSm => Self::Sm,
            Self::CompactMd | Self::InputMd => Self::Md,
            Self::CompactLg | Self::InputLg => Self::Lg,
            Self::CompactXl | Self::InputXl => Self::Xl,
            other => other,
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
/// 默认变体为 `Default` 的位置（页头、批量操作条）上，写了 `Color::Danger` 而没写变体的动作取 `Outline`，见 [`Self::variant_for`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionDefault {
    pub variant: Variant,
    pub size: Size,
    /// 画成 ActionIcon 的控件（`ActionIcon` 与带 `hidden_label` 的触发器）取这一档，边长与同位置按钮的高度对齐。
    pub icon_size: Size,
}

impl PositionDefault {
    /// 表格行内动作：紧凑 subtle，颜色照调用方。
    pub const TABLE_ROW: Self = Self {
        variant: Variant::Subtle,
        size: Size::CompactXs,
        icon_size: Size::Sm,
    };
    /// 页头动作区：中性按钮，页面主入口显式写 `Filled`。
    pub const PAGE_HEADER: Self = Self {
        variant: Variant::Default,
        size: Size::Sm,
        icon_size: Size::InputSm,
    };
    /// 批量操作栏的动作区：和页头同是工具栏，取同一套默认，不比行内动作更重。
    pub const ACTION_BAR: Self = Self::PAGE_HEADER;
    /// 表格工具条的产品动作：取页头默认，`Sm` 不写尺寸属性，按钮因此随工具条 `toolbar_size` 取档。
    pub const TABLE_TOOLBAR: Self = Self::PAGE_HEADER;

    /// 没写变体时取的变体。default 变体不带颜色，危险色动作在这里改取 outline，红色才留得住。
    pub fn variant_for(self, color: crate::sdui::Color) -> Variant {
        if self.variant == Variant::Default && color == crate::sdui::Color::Danger {
            Variant::Outline
        } else {
            self.variant
        }
    }
}
