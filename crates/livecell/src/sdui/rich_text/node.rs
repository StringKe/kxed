//! 已校验的文档树。只有 `parse` 能构造它，持有它就意味着节点、标记与属性都在白名单内。

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Block {
    Paragraph {
        layout: Layout,
        content: Vec<Inline>,
    },
    Heading {
        level: u8,
        layout: Layout,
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
    /// 各行的格子数相同。
    Table(Vec<Vec<Cell>>),
}

/// 段落与标题的排版档位，`None` 是默认。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) align: Option<&'static str>,
    pub(super) line_height: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) header: bool,
    /// 只有段落，至少一个。
    pub(super) content: Vec<Block>,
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
    pub(super) underline: bool,
    pub(super) strike: bool,
    pub(super) style: Option<TextStyle>,
    pub(super) link: Option<LinkRef>,
}

/// 文字样式的三个档位，至少有一个。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TextStyle {
    pub(super) color: Option<&'static str>,
    pub(super) background: Option<&'static str>,
    pub(super) size: Option<&'static str>,
}

/// 链接指向一个网址，或指向字段声明的一个目标；目标的真实地址由展示方解析。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LinkRef {
    Href(String),
    Target(String),
}
