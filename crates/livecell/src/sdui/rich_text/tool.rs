//! 工具集合。字段工具栏与解析规则读同一张表：选了哪些工具，就放开哪些节点、标记与属性取值。

/// 富文本工具。`Outdent`、`Indent`、`ClearFormat`、`Undo`、`Redo` 只对应编辑命令，其余各放开一种节点、标记或属性；四个对齐工具各放开自己那一个取值。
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
    /// 默认工具栏：除 `Image` 外的全部工具。`Image` 要先声明图片地址才生效，不默认开。
    pub const DEFAULT: &[Self] = &[
        Self::Heading2,
        Self::Heading3,
        Self::Bold,
        Self::Italic,
        Self::Underline,
        Self::Strike,
        Self::TextColor,
        Self::Highlight,
        Self::FontSize,
        Self::LineHeight,
        Self::ClearFormat,
        Self::AlignLeft,
        Self::AlignCenter,
        Self::AlignRight,
        Self::AlignJustify,
        Self::BulletList,
        Self::NumberList,
        Self::Outdent,
        Self::Indent,
        Self::Quote,
        Self::Code,
        Self::Link,
        Self::Table,
        Self::Undo,
        Self::Redo,
    ];

    /// 浏览器与服务端共用的 wire 名，写进编辑器配置与工具栏按钮；全部是合法标识符，模板里能直接做成员访问。
    pub(crate) const fn slug(self) -> &'static str {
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

    /// 工具集合按位存放时本工具占的那一位。
    pub(super) const fn bit(self) -> u32 {
        1 << self as u32
    }
}
