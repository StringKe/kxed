//! 启动时把发布的 Markdown 读进内存：生成渲染结果、大区与分组目录、相邻页面索引及全文检索语料，运行期全程内存只读。
//! 发布范围是 `nav.toml` 列出的文档加每个示例的 README；其余仓库文件的链接改指 GitHub。
//! 过长的文档拆成子页，子页紧跟在整篇之后，阅读顺序上它们是同一篇的各节。

mod doc;
mod files;
mod links;
mod moves;
mod nav;
mod render;
mod search;
mod split;

pub use doc::Doc;
pub use links::{decode_path, example_route};
pub use nav::{Section, EXAMPLES};
pub use render::{code_block, diagram, escape, pieces, DemoBlock, Piece, TocEntry};
pub use search::SiteSearch;
pub use split::DocPartNames;

use crate::config::NavSection;
use links::{Linker, Routes};
use moves::{legacy_route, part_moves};
use nav::{entries, place, section_slot, Entry};
use split::names_of;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub struct Library {
    /// 先是各大区的页面（按 `nav.toml` 顺序，子页紧跟整篇），后是示例 README。
    docs: Vec<Doc>,
    sections: Vec<Section>,
    by_route: HashMap<String, usize>,
    routes: Routes,
    moved: Vec<(String, String)>,
    pub repository: String,
}

impl Library {
    pub fn load(
        root: &Path,
        nav: &[NavSection],
        repository: String,
        names: &DocPartNames,
    ) -> std::io::Result<Self> {
        let pages = nav.iter().flat_map(|section| {
            section
                .group
                .iter()
                .flat_map(|group| group.pages.iter().map(|page| page.path.as_str()))
        });
        let collected = files::collect(root, pages)?;
        let mut sources = Vec::with_capacity(collected.len());
        let mut lastmods = HashMap::with_capacity(collected.len());
        for file in collected {
            if let Some(date) = file.lastmod {
                lastmods.insert(file.path.clone(), date);
            }
            sources.push((file.path, file.content));
        }
        Ok(Self::build_named(sources, lastmods, nav, repository, names))
    }

    /// 子页地址全部按标题自动取名；站点启动用 [`Library::load`] 带上登记过的短名。
    #[cfg(test)]
    pub fn build(sources: Vec<(String, String)>, nav: &[NavSection], repository: String) -> Self {
        Self::build_named(
            sources,
            HashMap::new(),
            nav,
            repository,
            &DocPartNames::new(),
        )
    }

    fn build_named(
        sources: Vec<(String, String)>,
        lastmods: HashMap<String, String>,
        nav: &[NavSection],
        repository: String,
        names: &DocPartNames,
    ) -> Self {
        let sources: HashMap<String, String> = sources.into_iter().collect();
        let entries = entries(&sources, nav);
        // 仓库 README 与各大区总览页对应的 README 在站内是生成的页面：指向它们的链接留在站内，带锚点的指向 GitHub 原文。
        let generated: HashMap<String, String> =
            std::iter::once(("README.md".to_owned(), "/docs".to_owned()))
                .chain(nav.iter().filter_map(|section| {
                    let landing = section.landing_route();
                    let dir = landing.strip_prefix("/docs/")?;
                    Some((format!("docs/{dir}/README.md"), landing.clone()))
                }))
                .collect();
        let mut routes: Routes = entries
            .iter()
            .map(|entry| (entry.path.to_owned(), entry.route.clone()))
            .collect();
        for (path, route) in &generated {
            routes.entry(path.clone()).or_insert_with(|| route.clone());
        }
        let generated: HashSet<String> = generated.into_keys().collect();
        let anchors = split::anchors(&entries, &sources, &routes, &generated, &repository, names);
        let linker = Linker {
            routes: &routes,
            generated: &generated,
            repository: &repository,
            anchors: &anchors,
        };
        let mut docs: Vec<Doc> = Vec::new();
        let mut sections: Vec<Section> = Vec::new();
        let mut moved: Vec<(String, String)> = Vec::new();
        for entry in &entries {
            let route = entry.route.clone();
            let old = entry
                .section
                .map(|_| legacy_route(entry.path))
                .filter(|old| *old != route);
            if let Some(old) = &old {
                moved.push((old.clone(), route.clone()));
            }
            let rendered = render::render(
                entry.path,
                &route,
                &sources[entry.path],
                &linker,
                names_of(names, entry.path),
            );
            let title = match entry.section {
                Some(_) => rendered
                    .title
                    .clone()
                    .unwrap_or_else(|| entry.path.to_owned()),
                None => nav::example_name(entry.path).to_owned(),
            };
            let slot = entry
                .section
                .map(|index| section_slot(&sections, nav, index));
            let root = docs.len();
            let lastmod = lastmods.get(entry.path).cloned();
            docs.push(page(
                entry,
                slot,
                route.clone(),
                &title,
                &title,
                rendered.head,
                None,
                lastmod.clone(),
            ));
            for part in rendered.parts {
                moved.extend(part_moves(old.as_deref(), &route, &part));
                let part_route = format!("{route}/{}", part.slug);
                docs.push(page(
                    entry,
                    slot,
                    part_route,
                    &part.title,
                    &title,
                    part.chunk,
                    Some(root),
                    lastmod.clone(),
                ));
            }
            docs[root].markdown = sources[entry.path].clone();
            docs[root].parts = root + 1..docs.len();
            if let Some(index) = entry.section {
                place(&mut sections, nav, index, entry.group, root..docs.len());
            }
        }
        let titles: HashMap<&str, (&str, &str)> = docs
            .iter()
            .filter(|doc| !doc.is_part())
            .map(|doc| (doc.path.as_str(), (doc.route.as_str(), doc.title.as_str())))
            .collect();
        for section in &mut sections {
            if let Some(config) = nav.iter().find(|config| config.key == section.key) {
                section.paths = nav::reading_paths(config, &titles);
            }
        }
        let by_route = docs
            .iter()
            .enumerate()
            .map(|(index, doc)| (doc.route.clone(), index))
            .collect();
        Self {
            docs,
            sections,
            by_route,
            routes,
            moved,
            repository,
        }
    }

    /// 已发布文档的路由，按仓库路径查；首页与特性展示据此链接，不写死地址。
    pub fn route(&self, path: &str) -> Option<&str> {
        self.routes.get(path).map(String::as_str)
    }

    /// 301 路径重定向表（源地址 -> 现行地址，含其下子页）。
    pub fn moved(&self) -> &[(String, String)] {
        &self.moved
    }

    /// 追加 `config/parts.toml` 中 `renamed` 登记的子页重定向项；目标地址未发布或源地址仍在发布列表中时返回错误。
    pub fn add_renamed(
        &mut self,
        renamed: impl IntoIterator<Item = (String, String)>,
    ) -> Result<(), String> {
        for (old, new) in renamed {
            if self.doc(&new).is_none() || self.doc(&old).is_some() {
                return Err(format!(
                    "site: parts.toml renames {old} to {new}, but {new} is not published or {old} still is"
                ));
            }
            self.moved.push((old, new));
        }
        Ok(())
    }

    pub fn doc(&self, route: &str) -> Option<&Doc> {
        self.by_route.get(route).map(|index| &self.docs[*index])
    }

    /// 全部页面：各大区的文档与子页（按阅读顺序）、示例 README。
    pub fn pages(&self) -> &[Doc] {
        &self.docs
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// 页面所在的大区；示例页没有。
    pub fn section_of(&self, doc: &Doc) -> Option<&Section> {
        doc.section.and_then(|index| self.sections.get(index))
    }

    /// 该区第一篇，总览页的「开始阅读」入口。
    pub fn first(&self, section: &Section) -> &Doc {
        &self.docs[section.range.start]
    }

    /// 路由是某个大区的总览页时返回这个大区。
    pub fn section_with_landing(&self, route: &str) -> Option<&Section> {
        self.sections
            .iter()
            .find(|section| section.landing == route)
    }

    pub fn section_by_key(&self, key: &str) -> Option<&Section> {
        self.sections.iter().find(|section| section.key == key)
    }

    /// 大区的分组与组内的页面，按 `nav.toml` 的顺序；子页紧跟各自的整篇。
    pub fn tree<'a>(&'a self, section: &'a Section) -> impl Iterator<Item = (&'a str, &'a [Doc])> {
        section
            .groups
            .iter()
            .map(|group| (group.title.as_str(), &self.docs[group.range.clone()]))
    }

    /// 拆成子页的整篇文档的子页。
    pub fn parts(&self, doc: &Doc) -> &[Doc] {
        &self.docs[doc.parts.clone()]
    }

    /// 子页所属的整篇文档；整篇文档自身返回 `None`。
    pub fn parent_of(&self, doc: &Doc) -> Option<&Doc> {
        doc.parent.and_then(|index| self.docs.get(index))
    }

    /// 同一大区内按阅读顺序的上一篇与下一篇，不越过大区边界；示例不参与。
    pub fn neighbors(&self, route: &str) -> (Option<&Doc>, Option<&Doc>) {
        let Some(index) = self.by_route.get(route).copied() else {
            return (None, None);
        };
        let Some(section) = self.section_of(&self.docs[index]) else {
            return (None, None);
        };
        let previous = (index > section.range.start).then(|| &self.docs[index - 1]);
        let next = (index + 1 < section.range.end).then(|| &self.docs[index + 1]);
        (previous, next)
    }

    /// 大区里整篇文档的篇数与字数；子页的内容已在整篇里，不重复计。
    pub fn counts(&self, section: &Section) -> (usize, usize) {
        self.tree(section)
            .flat_map(|(_, docs)| docs.iter())
            .filter(|doc| !doc.is_part())
            .fold((0, 0), |(docs, chars), doc| (docs + 1, chars + doc.chars()))
    }

    pub fn edit_url(&self, path: &str) -> String {
        format!("{}/edit/main/{path}", self.repository)
    }
}

#[allow(clippy::too_many_arguments)]
fn page(
    entry: &Entry<'_>,
    section: Option<usize>,
    route: String,
    title: &str,
    doc_title: &str,
    chunk: render::Chunk,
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

/// 本页目录超过这么多条时只列二级标题，长合同文档的目录才能一屏看完。
const OUTLINE_LIMIT: usize = 24;

/// 本页目录要列的条目：短文档列二、三级标题，长文档只列二级标题。
pub fn outline(toc: &[TocEntry]) -> Vec<&TocEntry> {
    let long = toc.len() > OUTLINE_LIMIT;
    toc.iter()
        .filter(|entry| !long || entry.level <= 2)
        .collect()
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::nav;
