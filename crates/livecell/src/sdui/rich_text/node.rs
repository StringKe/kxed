//! 已校验的文档树。只有 `parse` 能构造它，持有它就意味着节点、标记与属性都在白名单内。

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Block {
    Paragraph(Vec<Inline>),
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    Blockquote(Vec<Block>),
    /// 代码块里的文字节点已拼成一段。
    Code(String),
    /// 每个列表项是一串块，第一个必为段落。
    BulletList(Vec<Vec<Block>>),
    OrderedList {
        start: u32,
        items: Vec<Vec<Block>>,
    },
    Image {
        token: String,
        alt: String,
        width: u16,
        height: u16,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Inline {
    Text { text: String, marks: Marks },
    HardBreak,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Marks {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) strike: bool,
    pub(super) link: Option<LinkRef>,
}

/// 链接指向一个网址，或指向字段声明的一个目标；目标的真实地址由展示方解析。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LinkRef {
    Href(String),
    Target(String),
}
