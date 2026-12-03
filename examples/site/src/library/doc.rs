//! 站点里的一页：一篇文档、一个示例的 README，或拆分文档的一个子页。

use super::{
    nav::Entry,
    render::{Chunk, DemoBlock, Term, TocEntry},
    search,
};
use std::ops::Range;

pub struct Doc {
    pub path: String,
    pub route: String,
    /// 左栏、搜索结果、上一篇下一篇与标签页里的名字：整篇文档取 Markdown 的一级标题，子页取二级标题，示例取目录名。
    pub title: String,
    /// 子页所属整篇的名字，其余与 `title` 相同。
    pub doc_title: String,
    /// 所在大区在 [`super::Library::sections`] 里的序号，示例不属于任何大区。
    pub section: Option<usize>,
    /// 搜索结果的分段名：「大区 · 分组」，示例是「示例」。
    pub trail: String,
    /// 所在大区是合同与设计文档（nav.toml 的 `contract`）：搜索时它的小节命中不压过教程里的正文命中。
    pub(super) contract: bool,
    /// 导航里写的一句话说明与读完得到什么，总览页用。
    pub summary: String,
    pub outcome: String,
    pub features: Vec<String>,
    /// 整篇文档的原始 Markdown（子页为空串），供 `/llms-full.txt` 与 `.md` 镜像端点使用。
    pub markdown: String,
    /// 文档源文件的最后修改日期（`YYYY-MM-DD`），供 `sitemap.xml` 与 `TechArticle` JSON-LD 使用。
    pub lastmod: Option<String>,
    pub html: String,
    /// 正文里的 `demo=` 代码块，按出现顺序；DocPage 挂载时据此为每个示例建状态。
    pub demos: Vec<DemoBlock>,
    pub toc: Vec<TocEntry>,
    /// 子页的整篇在 `docs` 里的序号。
    pub(super) parent: Option<usize>,
    /// 整篇之后紧跟着的子页。
    pub(super) parts: Range<usize>,
    pub(super) text: String,
    /// 正文与小节标题的小写副本，搜索用。
    pub(super) lower: String,
    pub(super) headings: String,
    /// 术语表的词条，搜索按词条名命中并直接链到所在行。
    pub(super) terms: Vec<Term>,
}

impl Doc {
    pub fn is_part(&self) -> bool {
        self.parent.is_some()
    }

    /// 搜索结果里的标题：子页写成「文档 · 小节」才分得清是哪一篇的。
    pub fn display_title(&self) -> String {
        if self.is_part() {
            format!("{} · {}", self.doc_title, self.title)
        } else {
            self.title.clone()
        }
    }

    /// 正文的字数（不含空白），官网的文档统计任务按它累计。
    pub fn chars(&self) -> usize {
        self.text.chars().filter(|c| !c.is_whitespace()).count()
    }

    /// 导航里写的一句话，没有时取正文第一句；两者都没有时为空。总览页的篇目说明用它。
    pub fn blurb(&self) -> String {
        if !self.summary.is_empty() {
            return self.summary.clone();
        }
        super::search::lead(&self.text).unwrap_or_default()
    }

    /// 搜索引擎与社交卡片里的页面说明：`blurb`，没有时取文档名。
    pub fn description(&self) -> String {
        let blurb = self.blurb();
        if blurb.is_empty() {
            self.doc_title.clone()
        } else {
            blurb
        }
    }

    pub(super) fn heading_text(&self) -> String {
        if self.is_part() {
            format!("{} {}", self.doc_title, self.title)
        } else {
            self.title.clone()
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn page(
    entry: &Entry<'_>,
    section: Option<usize>,
    route: String,
    title: &str,
    doc_title: &str,
    chunk: Chunk,
    parent: Option<usize>,
    lastmod: Option<String>,
) -> Doc {
    let outline: Vec<&str> = chunk.toc.iter().map(|item| item.text.as_str()).collect();
    let headings = search::fold(&outline.join("\n"));
    Doc {
        path: entry.path.to_owned(),
        route,
        title: title.to_owned(),
        doc_title: doc_title.to_owned(),
        section,
        trail: entry.trail.clone(),
        contract: entry.contract,
        summary: entry.summary.to_owned(),
        outcome: entry.outcome.to_owned(),
        features: if parent.is_none() {
            entry.features.to_vec()
        } else {
            Vec::new()
        },
        markdown: String::new(),
        lastmod,
        html: chunk.html,
        demos: chunk.demos,
        toc: chunk.toc,
        parent,
        parts: 0..0,
        headings,
        terms: chunk.terms,
        lower: search::fold(&chunk.text),
        text: chunk.text,
    }
}
