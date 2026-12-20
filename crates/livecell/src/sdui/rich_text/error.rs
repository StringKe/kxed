//! 文档解析失败的位置与分类。

use std::fmt;

/// 富文本文档没通过白名单校验。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichTextError {
    path: String,
    kind: RichTextErrorKind,
}

impl RichTextError {
    pub(super) fn new(path: String, kind: RichTextErrorKind) -> Self {
        Self { path, kind }
    }

    /// 出错位置，kxed 字段路径写法，例如 `content.2.content.0.marks.1.attrs.href`；根是空串。
    pub fn path(&self) -> &str {
        &self.path
    }

    pub const fn kind(&self) -> RichTextErrorKind {
        self.kind
    }
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RichTextErrorKind {
    /// 节点类型在白名单外，或所选工具没放开它。
    UnknownNode,
    /// 标记类型在白名单外，或所选工具没放开它。
    UnknownMark,
    /// 节点、标记或 `attrs` 上多出来的键，含值为 `null` 的键。
    UnknownAttribute,
    MissingAttribute,
    /// 属性的类型或取值不合规：链接地址、图片 token、宽高、标题级别这些。
    InvalidAttribute,
    /// 形状不是对象或数组、子节点位置不合 schema、文字为空、同种标记重复。
    InvalidContent,
    TooDeep,
    TooLarge,
}

impl fmt::Display for RichTextError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let problem = match self.kind {
            RichTextErrorKind::UnknownNode => "node is not allowed",
            RichTextErrorKind::UnknownMark => "mark is not allowed",
            RichTextErrorKind::UnknownAttribute => "key is not allowed",
            RichTextErrorKind::MissingAttribute => "attribute is missing",
            RichTextErrorKind::InvalidAttribute => "attribute value is invalid",
            RichTextErrorKind::InvalidContent => "content is malformed",
            RichTextErrorKind::TooDeep => "nesting is too deep",
            RichTextErrorKind::TooLarge => "document is too large",
        };
        if self.path.is_empty() {
            write!(formatter, "rich text {problem}")
        } else {
            write!(formatter, "rich text {problem} at `{}`", self.path)
        }
    }
}

impl std::error::Error for RichTextError {}
