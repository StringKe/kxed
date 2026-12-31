//! Panel 布局与导航分组：`layout` 选定的摆放落到外壳上，`group` 声明的分组在 `mix` 下成为顶栏一级、侧栏只放当前分组。

use super::{Access, Counter};
use crate::fly::panel::{Label, Layout, Panel};
use crate::fly::resource::tests::support::Notes;
use crate::sdui::{LivecellRuntime, PreEscaped, RouteSkeleton, Viewer};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

fn counter() -> Counter {
    Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    }
}

fn grouped(layout: Option<Layout>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let mut panel = Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .page("work", "Workbench", counter)
        .group(
            Label::new(|_| "Content").icon(PreEscaped::new("C")),
            |panel| {
                panel
                    .resource(Notes::seed())
                    .page("drafts", "Drafts", counter)
            },
        );
    if let Some(layout) = layout {
        panel = panel.layout(layout);
    }
    panel.register(&runtime).unwrap();
    runtime
}

async fn html(runtime: &LivecellRuntime, path: &str) -> String {
    let page = runtime
        .mount(path, None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    page.html
}

fn aside(html: &str) -> &str {
    let start = html.find("<aside").expect("sidebar");
    &html[start..start + html[start..].find("</aside>").expect("sidebar end")]
}

#[tokio::test]
async fn panels_default_to_the_side_layout_and_show_groups_as_sidebar_sections() {
    let html = html(&grouped(None), "/admin/notes").await;
    assert!(html.contains("data-kxed-layout=\"side\""), "{html}");
    assert!(html.contains("data-kxed-content=\"wide\""), "{html}");
    assert!(html.contains("data-kxed-content-width=\"wide\""), "{html}");
    assert!(!html.contains("kxed-panel-tabs"), "{html}");
    let aside = aside(&html);
    let group = aside.find(">Content<").expect("group header");
    assert!(
        aside.find("href=\"/admin/work\"").expect("ungrouped entry") < group,
        "{aside}"
    );
    assert!(aside[group..].contains("href=\"/admin/notes\""), "{aside}");
    assert!(aside[group..].contains("href=\"/admin/drafts\""), "{aside}");
}

#[tokio::test]
async fn links_to_every_resource_page_carry_the_shape_that_page_declares() {
    let runtime = grouped(None);
    let work = html(&runtime, "/admin/work").await;
    let list = "data-kxed-skeleton=\"list/n0.2kcl\"";
    assert!(link(&work, "/admin/notes").contains(list), "{work}");
    assert!(
        !link(&work, "/admin/work").contains("data-kxed-skeleton"),
        "{work}"
    );

    let notes = html(&runtime, "/admin/notes").await;
    for (href, shape) in [
        ("/admin/notes/create", "form/i"),
        ("/admin/notes/1", "detail/l(x)"),
        ("/admin/notes/1/edit", "form/3i"),
    ] {
        let declared = format!("data-kxed-skeleton=\"{shape}\"");
        assert!(link(&notes, href).contains(&declared), "{href}: {notes}");
    }
    let create = html(&runtime, "/admin/notes/create").await;
    let main = &create[create.find("<main").expect("content")..];
    assert!(link(main, "/admin/notes").contains(list), "{main}");
}

fn link<'a>(html: &'a str, href: &str) -> &'a str {
    let at = html.find(&format!("href=\"{href}\"")).expect(href);
    let start = html[..at].rfind("<a ").unwrap();
    &html[start..start + html[start..].find('>').unwrap()]
}

#[tokio::test]
async fn a_custom_page_declares_its_own_skeleton_shape_after_its_registration() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .page("work", "Workbench", counter)
        .page("stats", "Stats", counter)
        .skeleton(RouteSkeleton::Dashboard)
        .page("settings", "Settings", counter)
        .skeleton(RouteSkeleton::TabbedForm)
        .register(&runtime)
        .unwrap();
    let html = html(&runtime, "/admin/work").await;
    let tag = |href: &str| link(&html, href);
    assert!(tag("/admin/stats").contains("data-kxed-skeleton=\"dashboard\""));
    assert!(tag("/admin/settings").contains("data-kxed-skeleton=\"form-tabs\""));
    assert!(!tag("/admin/work").contains("data-kxed-skeleton"));
}

#[tokio::test]
async fn groups_collapse_and_each_panel_keeps_its_own_sidebar_preference() {
    let html = html(&grouped(None), "/admin/work").await;
    assert!(
        html.contains("data-kxed-sidebar-key=\"kxed-sidebar:admin\""),
        "{html}"
    );
    let aside = aside(&html);
    let header = aside.find(">Content<").expect("group header");
    let button = &aside[aside[..header].rfind("<button").expect("toggle button")..header];
    assert!(button.contains("aria-expanded=\"true\""), "{button}");
}

#[tokio::test]
async fn mix_puts_groups_in_the_topbar_and_only_the_current_group_in_the_sidebar() {
    let runtime = grouped(Some(Layout::mix()));
    let html = html(&runtime, "/admin/notes/1").await;
    assert!(html.contains("data-kxed-layout=\"mix\""), "{html}");
    let topbar = &html[html.find("class=\"kxed-panel-topbar\"").unwrap()..];
    let topbar = &topbar[..topbar.find("</header>").unwrap()];
    assert!(topbar.contains("href=\"/admin/work\""), "{topbar}");
    assert!(topbar.contains(">Content<"), "{topbar}");
    let aside = aside(&html);
    assert!(
        aside.contains("href=\"/admin/notes\"") && aside.contains("href=\"/admin/drafts\""),
        "{aside}"
    );
    assert!(!aside.contains("href=\"/admin/work\""), "{aside}");

    let ungrouped = self::html(&runtime, "/admin/work").await;
    assert!(!ungrouped.contains("<aside"), "{ungrouped}");
}

#[tokio::test]
async fn layout_switches_reach_the_shell_and_tabs_are_scoped_to_the_panel() {
    let layout = Layout::top()
        .without_fixed_header()
        .tabs_bar()
        .width(crate::sdui::ContentWidth::Full);
    let html = html(&grouped(Some(layout)), "/admin/notes/1").await;
    assert!(html.contains("data-kxed-layout=\"top\""), "{html}");
    assert!(html.contains("data-kxed-header=\"static\""), "{html}");
    assert!(html.contains("data-kxed-content=\"full\""), "{html}");
    assert!(html.contains("data-kxed-content-width=\"full\""), "{html}");
    assert!(
        html.contains("data-kxed-tabs-key=\"kxed-tabs:admin\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-tab-path=\"/admin/notes/1\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-tab-title=\"First note\""),
        "{html}"
    );
}

/// 分组默认可折叠；`without_collapsible_groups` 之后分组一直展开，不挂折叠组件。
#[tokio::test]
async fn navigation_groups_collapse_unless_the_panel_turns_it_off() {
    let collapsible = html(&grouped(None), "/admin/work").await;
    assert!(
        aside(&collapsible).contains("kxedNavGroup()"),
        "{collapsible}"
    );

    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .without_collapsible_groups()
        .page("work", "Workbench", counter)
        .group(Label::new(|_| "Content"), |panel| {
            panel.page("drafts", "Drafts", counter)
        })
        .register(&runtime)
        .unwrap();
    let fixed = html(&runtime, "/admin/work").await;
    let sidebar = aside(&fixed);
    assert!(sidebar.contains("Content"), "{sidebar}");
    assert!(!sidebar.contains("kxedNavGroup()"), "{sidebar}");
}
