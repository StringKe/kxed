//! 左栏目录与垂直带图标的大区导航；右栏与窄屏本页目录见 `toc` 子模块。

mod toc;

pub use toc::{mobile_toc, toc};

use super::{icons, Place};
use crate::catalog::Catalog;
use crate::library::{example_route, Library, Section, EXAMPLES};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlDiv, HtmlLi, HtmlNav, HtmlP, HtmlSpan, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

struct Item {
    label: String,
    href: String,
    nested: bool,
    step: Option<usize>,
}

impl Item {
    fn plain(label: &str, href: impl Into<String>) -> Self {
        Self {
            label: label.to_owned(),
            href: href.into(),
            nested: false,
            step: None,
        }
    }
}

fn section_icon(key: &str) -> &'static str {
    match key {
        "tutorial" => icons::TERMINAL,
        "concepts" => icons::LAYERS,
        "reference" => icons::BOOK,
        "architecture" => icons::CPU,
        "operations" => icons::SERVER,
        "faq" => icons::HELP,
        _ => icons::COMPASS,
    }
}

/// 左栏顶部的垂直带图标大区导航列表：清晰展示文档全景，一键切换大区。
fn section_switcher(library: &Library, active_key: Option<&str>) -> Html {
    let row = |label: &str, href: &str, icon: &str, active: bool| {
        let mut link = HtmlA::new()
            .class("site-section-row")
            .href(href.to_owned())
            .data("livecell-navigate", "")
            .child(
                HtmlSpan::new()
                    .class("site-section-icon")
                    .aria("hidden", "true")
                    .child(Html::dangerously_from_raw(icon))
                    .to_html(),
            )
            .child(
                HtmlSpan::new()
                    .class("site-section-label")
                    .child(Html::text(label))
                    .to_html(),
            );
        if active {
            link = link.aria("current", "true");
        }
        HtmlLi::new().child(link.to_html()).to_html()
    };
    let mut items = vec![row(
        "文档导览",
        "/docs",
        icons::COMPASS,
        active_key.is_none(),
    )];
    items.extend(library.sections().iter().map(|section| {
        row(
            &section.title,
            &section.landing,
            section_icon(&section.key),
            active_key == Some(section.key.as_str()),
        )
    }));
    HtmlUl::new()
        .class("site-section-switcher")
        .aria("label", "文档大区导航")
        .children(items)
        .to_html()
}

/// `/docs` 文档首页的左栏：顶部大区导航列表，下方列出新手起步必读路线。
pub fn docs_home_sidebar(library: &Library) -> Html {
    let quick_paths = [
        "docs/guide/01-start.md",
        "docs/guide/02-procedures.md",
        "docs/guide/05-database.md",
        "docs/guide/07-auth.md",
        "docs/MODEL.md",
        "docs/CONFIGURATION.md",
    ];
    let quick_items = quick_paths.iter().enumerate().filter_map(|(idx, path)| {
        let doc = library.doc(library.route(path)?)?;
        Some(Item {
            label: doc.title.clone(),
            href: doc.route.clone(),
            nested: false,
            step: Some(idx + 1),
        })
    });
    HtmlNav::new()
        .class("site-sidebar-nav")
        .aria("label", "文档目录")
        .child(section_switcher(library, None))
        .child(group_html("推荐起步顺序", quick_items, "/docs"))
        .to_html()
}

/// 当前大区的左栏：顶部是垂直大区导航，接着是本区「总览与路线」，再按业务分组列出各篇。
pub fn sidebar(library: &Library, section: &Section, current: &str, path: Option<&str>) -> Html {
    let overview = group_html(
        &format!("{}概览", section.title),
        [Item::plain("总览与阅读路线", section.landing.clone())].into_iter(),
        current,
    );
    let numbered = section.key == "tutorial";
    let mut step = 0usize;
    let groups: Vec<Html> = library
        .tree(section)
        .map(|(group, docs)| {
            let items: Vec<Item> = docs
                .iter()
                .filter(|doc| !doc.is_part() || Some(doc.path.as_str()) == path)
                .map(|doc| {
                    let num = if numbered && !doc.is_part() {
                        step += 1;
                        Some(step)
                    } else {
                        None
                    };
                    Item {
                        label: doc.title.clone(),
                        href: doc.route.clone(),
                        nested: doc.is_part(),
                        step: num,
                    }
                })
                .collect();
            group_html(group, items.into_iter(), current)
        })
        .collect();
    HtmlNav::new()
        .class("site-sidebar-nav")
        .aria("label", "文档目录")
        .child(section_switcher(library, Some(&section.key)))
        .child(overview)
        .children(groups)
        .to_html()
}

/// 示例栏目的左栏：全部示例入口，下面按分类列出。
pub fn examples_sidebar(catalog: &Catalog, current: &str) -> Html {
    let overview = group_html(
        EXAMPLES,
        [Item::plain("全部示例与在线演示", "/examples")].into_iter(),
        current,
    );
    let groups = catalog
        .categories()
        .into_iter()
        .map(|(category, examples)| {
            let items = examples
                .into_iter()
                .map(|example| Item::plain(&example.name, example_route(&example.name)));
            group_html(category, items, current)
        });
    HtmlNav::new()
        .class("site-sidebar-nav")
        .aria("label", "示例目录")
        .child(overview)
        .children(groups)
        .to_html()
}

/// 组件库展厅的左栏：总览入口与 6 大分类下的全部实时组件直达链接。
pub fn components_sidebar(active_group: Option<&str>) -> Html {
    use crate::pages::components::catalog::GROUPS;
    let overview_href = match active_group {
        Some(id) => format!("/components?group={id}"),
        None => "/components".to_owned(),
    };
    let overview = group_html(
        "组件库",
        [
            Item::plain("全部组件一览", "/components"),
            Item::plain("SDUI 参考手册", "/docs/reference/sdui"),
        ]
        .into_iter(),
        &overview_href,
    );
    let groups = GROUPS.iter().map(|group| {
        let items = group
            .items
            .iter()
            .map(|item| Item::plain(item.title, format!("/components#{}", item.id)));
        group_html(group.title, items, &overview_href)
    });
    HtmlNav::new()
        .class("site-sidebar-nav")
        .aria("label", "组件目录")
        .child(overview)
        .children(groups)
        .to_html()
}

/// 抽屉顶部的栏目列表：顶栏在窄屏放不下各大区，在这里一并列出。
pub fn sections_nav(library: &Library, place: Place<'_>) -> Html {
    let guide = Item::plain("文档导览", "/docs");
    let components = Item::plain("组件库", "/components");
    let sections = library
        .sections()
        .iter()
        .map(|section| Item::plain(&section.title, section.landing.clone()));
    let examples = Item::plain(EXAMPLES, "/examples");
    let current = match place {
        Place::Home | Place::Missing => "/".to_owned(),
        Place::Docs => "/docs".to_owned(),
        Place::Components => components.href.clone(),
        Place::Examples => examples.href.clone(),
        Place::Section(section) => section.landing.clone(),
    };
    HtmlNav::new()
        .class("site-sidebar-nav site-sidebar-sections")
        .aria("label", "栏目")
        .child(group_html(
            "栏目",
            [guide, components]
                .into_iter()
                .chain(sections)
                .chain([examples]),
            &current,
        ))
        .to_html()
}

fn group_html(title: &str, items: impl Iterator<Item = Item>, current: &str) -> Html {
    let items = items.map(|item| {
        let mut link = HtmlA::new()
            .class(if item.nested {
                "site-sidebar-link site-sidebar-nested"
            } else {
                "site-sidebar-link"
            })
            .href(item.href.clone());
        if let Some((_, fragment)) = item.href.split_once('#') {
            if !fragment.is_empty() {
                link = link.data("site-anchor-target", fragment.to_owned());
            }
        } else {
            link = link.data("livecell-navigate", "");
        }
        if let Some(step) = item.step {
            link = link.child(
                HtmlSpan::new()
                    .class("site-sidebar-num")
                    .child(Html::text(&format!("{step:02}")))
                    .to_html(),
            );
        }
        link = link.child(
            HtmlSpan::new()
                .class("site-sidebar-text")
                .child(Html::text(&item.label))
                .to_html(),
        );
        if item.href == current {
            link = link.aria("current", "page");
        }
        HtmlLi::new().child(link.to_html()).to_html()
    });
    HtmlDiv::new()
        .class("site-sidebar-group")
        .child(
            HtmlP::new()
                .class("site-sidebar-heading")
                .child(Html::text(title))
                .to_html(),
        )
        .child(
            HtmlUl::new()
                .class("site-sidebar-list")
                .children(items)
                .to_html(),
        )
        .to_html()
}
