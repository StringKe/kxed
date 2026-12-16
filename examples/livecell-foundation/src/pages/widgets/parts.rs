//! 交互组件页的组件声明与演示数据：`render` 与 `event` 复用同一纯函数声明，折叠面板的 `change` 按渲染时的面板集合解析事件。

use kxed::plugins::livecell::sdui::{
    search_loader, Collapse, CollapsePanel, GlobalSearchSource, Schema, SchemaNode, SearchResult,
    Spoiler, Tab, Tabs,
};
use kxed::view::{view, View};

pub const TABS: [(&str, &str); 3] = [
    ("overview", "Overview"),
    ("activity", "Activity"),
    ("settings", "Settings"),
];

pub const INSTALL: &str = "cargo add kxed --features livecell-sdui";

const PAGES: [(&str, &str, &str); 6] = [
    (
        "Action positions",
        "/action-positions",
        "Header and row button defaults",
    ),
    ("Users", "/users", "Searchable user table"),
    ("Order detail", "/detail", "Read-only order record"),
    ("Notes", "/notes", "Fly resource list"),
    ("Editors", "/editors", "Rich text and code editors"),
    ("Live events", "/events", "Field update timing"),
];

/// 站内页面目录：按标题或说明的子串匹配，不区分大小写。
pub fn search_source() -> impl GlobalSearchSource {
    search_loader(|query| async move {
        let term = query.term().to_lowercase();
        Ok(PAGES
            .iter()
            .filter(|(title, _, description)| {
                title.to_lowercase().contains(&term) || description.to_lowercase().contains(&term)
            })
            .map(|(title, url, description)| {
                SearchResult::new(*title, *url)
                    .description(*description)
                    .group("Pages")
            })
            .collect())
    })
}

pub fn tabs(open: &[(&'static str, &'static str)], path: &str, query: Option<&str>) -> Tabs {
    Tabs::make("workspace")
        .persist_tab()
        .location(path, query)
        .editable_card("close_tab")
        .tabs(open.iter().map(|(slug, label)| {
            Tab::make(*label)
                .slug(*slug)
                .schema(Schema::new().view(paragraph(format!("{label} panel"))))
        }))
}

pub fn spoiler() -> Spoiler {
    let lines = [
        "Tables keep their query in the URL, so a reload returns to the same page.",
        "Notifications pause while the pointer rests on them.",
        "Tabs move focus with the arrow keys and switch on Enter.",
        "Search results open with the keyboard without another request.",
    ];
    Spoiler::make("release-notes")
        .max_height("3rem")
        .content(SchemaNode::view(view! {
            @for line in lines key=line {
                <p>{line}</p>
            }
        }))
}

pub fn collapse() -> Collapse {
    Collapse::make("faq").live().panels([
        CollapsePanel::make("billing", "How is usage billed?")
            .schema(Schema::new().view(paragraph("Usage is billed monthly per workspace.".into()))),
        CollapsePanel::make("export", "Can I export my data?")
            .schema(Schema::new().view(paragraph("Every table exports to CSV.".into()))),
    ])
}

fn paragraph(text: String) -> impl View {
    view! { <p>{text}</p> }
}
