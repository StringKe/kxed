//! entry 的排版装饰：对齐、字号、字重与图标位置。它们都是每个 entry 一个取值的参数，
//! 与 `ColumnAlign` 同理写成 inline style，不为每个取值新增 utility class。
//! 跨列与内容槽复用 schema 层的 `ColumnSpan` 与 `FieldSlots`，语义色复用 `Color`。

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

/// 值的字号。`Medium` 跟随主题正文字号，因此不写声明。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntrySize {
    Small,
    #[default]
    Medium,
    Large,
}

impl EntrySize {
    pub const fn style(self) -> Option<&'static str> {
        match self {
            Self::Small => Some("font-size:0.8125rem"),
            Self::Medium => None,
            Self::Large => Some("font-size:1.125rem"),
        }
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
