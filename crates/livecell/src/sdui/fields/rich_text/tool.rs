//! 工具栏里可点名的常用工具。名字在浏览器端换成对应的 Jodit 控件。

/// 富文本工具。要用这里没有列出的 Jodit 控件或自定义按钮，经 `RichText::options` 设 Jodit 的 `buttons` 或 `extraButtons`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RichTextTool {
    Heading2,
    Heading3,
    Bold,
    Italic,
    Underline,
    Strike,
    TextColor,
    Highlight,
    FontSize,
    LineHeight,
    ClearFormat,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignJustify,
    BulletList,
    NumberList,
    Outdent,
    Indent,
    Quote,
    Code,
    Link,
    Image,
    Table,
    Undo,
    Redo,
}

impl RichTextTool {
    /// 写进编辑器配置的名字。
    pub(super) const fn slug(self) -> &'static str {
        match self {
            Self::Heading2 => "heading2",
            Self::Heading3 => "heading3",
            Self::Bold => "bold",
            Self::Italic => "italic",
            Self::Underline => "underline",
            Self::Strike => "strike",
            Self::TextColor => "textColor",
            Self::Highlight => "highlight",
            Self::FontSize => "fontSize",
            Self::LineHeight => "lineHeight",
            Self::ClearFormat => "clearFormat",
            Self::AlignLeft => "alignLeft",
            Self::AlignCenter => "alignCenter",
            Self::AlignRight => "alignRight",
            Self::AlignJustify => "alignJustify",
            Self::BulletList => "bullet",
            Self::NumberList => "number",
            Self::Outdent => "outdent",
            Self::Indent => "indent",
            Self::Quote => "quote",
            Self::Code => "code",
            Self::Link => "link",
            Self::Image => "image",
            Self::Table => "table",
            Self::Undo => "undo",
            Self::Redo => "redo",
        }
    }
}
