//! 导航结构：顶栏的大区与左栏的分组，以及按 `nav.toml` 顺序排出的发布条目。

use super::links::example_route;
use crate::config::NavSection;
use std::collections::HashMap;
use std::ops::Range;

pub const EXAMPLES: &str = "示例";

pub struct Group {
    pub title: String,
    pub(super) range: Range<usize>,
}

/// 总览页的一条阅读路径，步骤是已发布页面的路由与名字。
pub struct ReadingPath {
    pub title: String,
    pub text: String,
    pub steps: Vec<(String, String)>,
}

/// 按 `nav.toml` 的阅读路径配置，把仓库路径换成已发布页面的路由与一级标题；没发布的步骤跳过。
pub(super) fn reading_paths(
    config: &NavSection,
    titles: &HashMap<&str, (&str, &str)>,
) -> Vec<ReadingPath> {
    config
        .path
        .iter()
        .map(|path| ReadingPath {
            title: path.title.clone(),
            text: path.text.clone(),
            steps: path
                .steps
                .iter()
                .filter_map(|step| {
                    let (route, title) = titles.get(step.as_str())?;
                    Some(((*route).to_owned(), (*title).to_owned()))
                })
                .collect(),
        })
        .collect()
}

/// 顶栏的一个大区，`range` 是它的页面在 `Library` 里的连续区间。
pub struct Section {
    pub key: String,
    pub title: String,
    pub summary: String,
    /// 站点生成的总览页路由，是这个大区的落地页。
    pub landing: String,
    pub lede: String,
    pub paths: Vec<ReadingPath>,
    pub(super) groups: Vec<Group>,
    pub(super) range: Range<usize>,
}

/// 构建时的一项发布内容；名字一律取文档的一级标题。
pub(super) struct Entry<'a> {
    pub path: &'a str,
    pub route: String,
    /// 在 `nav.toml` 里的大区序号；示例不属于任何大区。
    pub section: Option<usize>,
    pub group: &'a str,
    pub trail: String,
    pub contract: bool,
    pub summary: &'a str,
    pub outcome: &'a str,
    pub features: &'a [String],
}

/// 导航里的发布条目，加上按路径排序的示例 README；导航里缺源文件的条目跳过。
pub(super) fn entries<'a>(
    sources: &'a HashMap<String, String>,
    nav: &'a [NavSection],
) -> Vec<Entry<'a>> {
    let mut entries = Vec::new();
    for (section_index, section) in nav.iter().enumerate() {
        for group in &section.group {
            for page in &group.pages {
                if sources.contains_key(&page.path) {
                    entries.push(Entry {
                        path: &page.path,
                        route: section.route(page),
                        section: Some(section_index),
                        group: &group.title,
                        trail: format!("{} · {}", section.title, group.title),
                        contract: section.contract,
                        summary: &page.summary,
                        outcome: &page.outcome,
                        features: &page.features,
                    });
                }
            }
        }
    }
    let mut examples: Vec<&str> = sources
        .keys()
        .map(String::as_str)
        .filter(|path| is_example_readme(path))
        .collect();
    examples.sort_unstable();
    entries.extend(examples.into_iter().map(|path| Entry {
        path,
        route: example_route(example_name(path)),
        section: None,
        group: EXAMPLES,
        trail: EXAMPLES.to_owned(),
        contract: false,
        summary: "",
        outcome: "",
        features: &[],
    }));
    entries
}

/// 示例的叫法：目录名。侧栏、标签页与页面标题都用它，不用各自 README 里写法不一的一级标题。
pub(super) fn example_name(path: &str) -> &str {
    path.strip_prefix("examples/")
        .and_then(|rest| rest.strip_suffix("/README.md"))
        .unwrap_or_default()
}

/// 下一个条目会落进的大区序号（`sections` 里的位置）：与上一个条目同属一个大区就沿用，否则是新的一项。
pub(super) fn section_slot(sections: &[Section], nav: &[NavSection], index: usize) -> usize {
    let same = sections
        .last()
        .is_some_and(|last| last.key == nav[index].key);
    if same {
        sections.len() - 1
    } else {
        sections.len()
    }
}

/// 把刚加入的页面区间记进大区与分组：同组的页面连续出现，组或大区变了就开新的一项。
pub(super) fn place(
    sections: &mut Vec<Section>,
    nav: &[NavSection],
    index: usize,
    group: &str,
    added: Range<usize>,
) {
    if section_slot(sections, nav, index) == sections.len() {
        let config = &nav[index];
        sections.push(Section {
            key: config.key.clone(),
            title: config.title.clone(),
            summary: config.summary.clone(),
            landing: config.landing_route(),
            lede: if config.lede.is_empty() {
                config.summary.clone()
            } else {
                config.lede.clone()
            },
            paths: Vec::new(),
            groups: Vec::new(),
            range: added.start..added.start,
        });
    }
    let Some(section) = sections.last_mut() else {
        return;
    };
    section.range.end = added.end;
    match section.groups.last_mut() {
        Some(last) if last.title == group => last.range.end = added.end,
        _ => section.groups.push(Group {
            title: group.to_owned(),
            range: added,
        }),
    }
}

fn is_example_readme(path: &str) -> bool {
    path.strip_prefix("examples/")
        .and_then(|rest| rest.strip_suffix("/README.md"))
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}
