//! 渲染结果的数据结构。

pub use super::terms::Term;
use pulldown_cmark::{html, Event, HeadingLevel};

pub struct TocEntry {
    pub level: u8,
    pub id: String,
    pub text: String,
}

/// 文档里一个 `demo=` 代码块：示例名与块里的源码（去掉末尾换行）。
pub struct DemoBlock {
    pub name: String,
    pub code: String,
}

/// 一个页面的渲染结果：整篇文档，或拆分后的一页。
#[derive(Default)]
pub struct Chunk {
    pub html: String,
    pub toc: Vec<TocEntry>,
    /// 去掉标记、标题与代码块的正文，一块一行，供搜索与摘要。
    pub text: String,
    /// 页内全部标题的 id，指向它们的锚点链接据此改到所在页。
    pub ids: Vec<String>,
    /// 术语表里的词条，搜索直接链到词条所在的行。
    pub terms: Vec<Term>,
    /// 页内按出现顺序的 `demo=` 代码块。
    pub demos: Vec<DemoBlock>,
}

pub struct Part {
    /// 二级标题的锚点 id，页内链接与标题锚点路径均按此匹配。
    pub id: String,
    /// 子页地址里的一段，小写英文短名。
    pub slug: String,
    pub title: String,
    pub chunk: Chunk,
}

/// 子页的二级标题：锚点 id、地址短名与标题文字。
pub(super) struct PartHead {
    pub id: String,
    pub slug: String,
    pub title: String,
}

/// 正在累积的一页：事件流、渲染结果与（子页的）二级标题；引言和未拆分的整篇没有标题。
#[derive(Default)]
pub(super) struct Open<'a> {
    pub events: Vec<Event<'a>>,
    pub chunk: Chunk,
    pub part: Option<PartHead>,
}

impl Open<'_> {
    pub fn seal(self) -> (Option<PartHead>, Chunk) {
        let mut chunk = self.chunk;
        html::push_html(&mut chunk.html, self.events.into_iter());
        (self.part, chunk)
    }
}

/// 读到一半的标题：级别、是否开启新子页、事件与纯文字。
pub(super) struct PendingHeading<'a> {
    pub level: HeadingLevel,
    pub starts_part: bool,
    pub events: Vec<Event<'a>>,
    pub text: String,
}

/// 没有拆分时 `parts` 为空，`head` 是整篇；拆分后 `head` 是第一个二级标题之前的引言。
pub struct Rendered {
    pub title: Option<String>,
    pub head: Chunk,
    pub parts: Vec<Part>,
}
