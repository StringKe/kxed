//! entry 的排版装饰：对齐、字号、字重与图标位置。它们都是每个 entry 一个取值的参数，与 `ColumnAlign` 同理写成 inline style，不为每个取值新增 utility class。
//! 跨列与内容槽复用 schema 层的 `ColumnSpan` 与 `FieldSlots`，语义色复用 `Color`。

use crate::sdui::schema::Size;

/// entry 内容的水平对齐。作用在 wrapper 上，label 与值一起跟随。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntryAlign {
    #[default]
    Start,
    Center,
    End,
}

impl EntryAlign {
    pub const fn style(self) -> Option<&'static str> {
        match self {
            Self::Start => None,
            Self::Center => Some("text-align:center"),
            Self::End => Some("text-align:end"),
        }
    }
}

/// 值的字号按共用的 `Size` 取同名字号档，与输入控件同一字阶；默认档 sm 跟随条目字号不写声明，紧凑档只对按钮有意义，按默认档画。
pub(crate) const fn text_size_style(size: Size) -> Option<&'static str> {
    match size {
        Size::Xs => Some("font-size:var(--kxed-font-size-xs)"),
        Size::Md => Some("font-size:var(--kxed-font-size-md)"),
        Size::Lg => Some("font-size:var(--kxed-font-size-lg)"),
        Size::Xl => Some("font-size:var(--kxed-font-size-xl)"),
        _ => None,
    }
}

/// 值的字重。`Normal` 跟随主题正文字重，因此不写声明。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntryWeight {
    Light,
    #[default]
    Normal,
    Medium,
    Semibold,
    Bold,
}

impl EntryWeight {
    pub const fn style(self) -> Option<&'static str> {
        match self {
            Self::Light => Some("font-weight:300"),
            Self::Normal => None,
            Self::Medium => Some("font-weight:500"),
            Self::Semibold => Some("font-weight:600"),
            Self::Bold => Some("font-weight:700"),
        }
    }
}
