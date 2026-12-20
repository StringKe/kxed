//! 工具集合。字段工具栏与解析规则读同一张表：选了哪些工具，就放开哪些节点与标记。

/// 富文本工具。`Outdent`、`Indent`、`Undo`、`Redo` 只对应编辑命令，其余各放开一种节点或标记。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RichTextTool {
    Bold,
    Italic,
    Strike,
    Link,
    Heading2,
    Heading3,
    Quote,
    Code,
    BulletList,
    NumberList,
    Outdent,
    Indent,
    Image,
    Undo,
    Redo,
}

impl RichTextTool {
    /// 默认工具栏：除 `Image` 外的全部工具。`Image` 要先声明图片地址才生效，不默认开。
    pub const DEFAULT: &[Self] = &[
        Self::Bold,
        Self::Italic,
        Self::Strike,
        Self::Link,
        Self::Heading2,
        Self::Heading3,
        Self::Quote,
        Self::Code,
        Self::BulletList,
        Self::NumberList,
        Self::Outdent,
        Self::Indent,
        Self::Undo,
        Self::Redo,
    ];

    /// 浏览器与服务端共用的 wire 名，写进编辑器配置与工具栏按钮；全部是合法标识符，模板里能直接做成员访问。
    pub(crate) const fn slug(self) -> &'static str {
        match self {
            Self::Bold => "bold",
            Self::Italic => "italic",
            Self::Strike => "strike",
            Self::Link => "link",
            Self::Heading2 => "heading2",
            Self::Heading3 => "heading3",
            Self::Quote => "quote",
            Self::Code => "code",
            Self::BulletList => "bullet",
            Self::NumberList => "number",
            Self::Outdent => "outdent",
            Self::Indent => "indent",
            Self::Image => "image",
            Self::Undo => "undo",
            Self::Redo => "redo",
        }
    }

    /// 工具集合按位存放时本工具占的那一位。
    pub(super) const fn bit(self) -> u16 {
        1 << self as u16
    }
}
