//! 左栏目录与垂直带图标的大区导航；右栏与窄屏本页目录见 `toc` 子模块。

mod toc;

pub use toc::{mobile_toc, toc};

use super::{icons, Place};
use crate::catalog::Catalog;
use crate::library::{example_route, Library, Section, EXAMPLES};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlDetails, HtmlDiv, HtmlLi, HtmlNav, HtmlP, HtmlSpan, HtmlSummary, HtmlUl, ToHtml,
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
        "文档首页",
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

pub fn docs_home_sidebar(library: &Library) -> Html {
    HtmlNav::new()
        .class("site-sidebar-nav")
        .aria("label", "文档目录")
        .child(section_switcher(library, None))
        .to_html()
}

pub fn sidebar(library: &Library, section: &Section, current: &str, path: Option<&str>) -> Html {
    let steps = library
        .quick_start()
        .map(|path| path.steps.as_slice())
        .unwrap_or_default();
    let groups: Vec<Html> = library
        .tree(section)
        .map(|(group, docs)| {
            let items: Vec<Item> = docs
                .iter()
                .filter(|doc| !doc.is_part() || Some(doc.path.as_str()) == path)
                .map(|doc| {
                    let step = steps
                        .iter()
                        .position(|(route, _)| route == &doc.route)
                        .map(|index| index + 1);
                    Item {
                        label: doc.title.clone(),
                        href: doc.route.clone(),
                        nested: doc.is_part(),
                        step,
                    }
                })
                .collect();
            let open = items.iter().any(|item| {
                item.href == current || (current == section.landing && item.step.is_some())
            });
            let mut details = HtmlDetails::new().class("site-sidebar-group");
            if open {
                details = details.open();
            }
            details
                .child(
                    HtmlSummary::new()
                        .class("site-sidebar-heading")
                        .child(Html::text(group))
                        .to_html(),
                )
                .child(item_list(items.into_iter(), current))
                .to_html()
        })
        .collect();
    HtmlNav::new()
        .class("site-sidebar-nav")
        .aria("label", "文档目录")
        .child(section_switcher(library, Some(&section.key)))
        .children(groups)
        .to_html()
}

/// 示例栏目的左栏：全部示例入口，下面按分类列出。
pub fn examples_sidebar(catalog: &Catalog, current: &str) -> Html {
    let overview = group_html(
        EXAMPLES,
        [Item::plain("案例与示例", "/examples")].into_iter(),
        current,
    );
    let groups = catalog
        .categories()
        .into_iter()
        .map(|(category, examples)| {
            let items = examples
                .into_iter()
                .map(|example| Item::plain(&example.title, example_route(&example.name)));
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
        "SDUI 组件库",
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
pub fn sections_nav(place: Place<'_>) -> Html {
    let current = match place {
        Place::Home | Place::Missing => "/",
        Place::Examples => "/examples",
        Place::Section(section) if section.key == "plugins" => "/plugins",
        Place::Docs | Place::Components | Place::Section(_) => "/docs",
    };
    HtmlNav::new()
        .class("site-sidebar-nav site-sidebar-sections")
        .aria("label", "主导航")
        .child(group_html(
            "站点",
            [
                Item::plain("文档", "/docs"),
                Item::plain("案例与示例", "/examples"),
                Item::plain("插件", "/plugins"),
            ]
            .into_iter(),
            current,
        ))
        .to_html()
}

fn group_html(title: &str, items: impl Iterator<Item = Item>, current: &str) -> Html {
    HtmlDiv::new()
        .class("site-sidebar-group")
        .child(
            HtmlP::new()
                .class("site-sidebar-heading")
                .child(Html::text(title))
                .to_html(),
        )
        .child(item_list(items, current))
        .to_html()
}

fn item_list(items: impl Iterator<Item = Item>, current: &str) -> Html {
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
    HtmlUl::new()
        .class("site-sidebar-list")
        .children(items)
        .to_html()
}
