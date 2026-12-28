//! Menu 与 ActionGroup 折叠的合同验证。断言只看公开 API 渲染出的 HTML；`contract` 另外比对生成的前端常量。

mod contract;
mod items;
mod overflow;

use crate::sdui::menu::{Menu, MenuItem, MenuPlacement};
use crate::sdui::schema::SchemaNode;
use crate::sdui::{Action, Link};

/// 取出第一个 `name="..."` 属性的值。
fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
}

/// 菜单项与触发按钮同档：`size` 同时写在触发按钮与根面板上，sm 两处都不写。
#[test]
fn menu_size_reaches_the_trigger_and_the_root_panel() {
    let html = Menu::make("More")
        .size(crate::sdui::Size::Md)
        .link(Link::make("Open", "/orders/7"))
        .render_to_string();
    let panel = &html[html.find("class=\"kxed-menu-panel\"").unwrap()..];
    assert_eq!(attribute(panel, "data-kxed-size"), Some("md"), "{html}");
    let trigger = &html[html.find("<button").unwrap()..];
    assert_eq!(attribute(trigger, "data-kxed-size"), Some("md"), "{html}");
    let md = Menu::make("More")
        .link(Link::make("Open", "/orders/7"))
        .render_to_string();
    assert!(!md.contains("data-kxed-size"), "{md}");
}

#[test]
fn menu_links_trigger_and_panel_with_menu_button_semantics() {
    let html = Menu::make("Order actions")
        .key("order-7")
        .placement(MenuPlacement::BottomStart)
        .action(Action::make("archive").label("Archive"))
        .link(Link::make("Open", "/orders/7"))
        .render_to_string();
    assert!(html.contains("data-livecell-menu=\"\""), "{html}");
    assert!(
        html.contains("data-livecell-key=\"menu:order-7\""),
        "{html}"
    );
    let trigger = &html[html.find("<button").unwrap()..];
    assert_eq!(attribute(trigger, "id"), Some("kxed-menu-order-7-trigger"));
    assert_eq!(attribute(trigger, "aria-haspopup"), Some("menu"));
    assert_eq!(
        attribute(trigger, "aria-controls"),
        Some("kxed-menu-order-7")
    );
    assert!(trigger.contains("x-bind:aria-expanded="));
    assert!(trigger.contains("x-on:keydown.arrow-down.prevent="));
    assert!(trigger.contains("x-on:keydown.arrow-up.prevent="));
    assert!(trigger.contains("kxed-menu-trigger"));
    let panel = &html[html.find("role=\"menu\"").unwrap()..];
    assert_eq!(
        attribute(panel, "aria-labelledby"),
        Some("kxed-menu-order-7-trigger")
    );
    assert!(html.contains("id=\"kxed-menu-order-7\""));
    assert!(html.contains("data-placement=\"bottom-start\""));
    assert!(html.contains("x-show=\"open\""));
    assert!(html.contains("x-on:click.outside=\"close()\""));
    assert!(html.contains(
        "x-data=\"kxedMenu({trigger: &#39;kxedMenuTrigger&#39;, panel: &#39;kxedMenuPanel&#39;})\""
    ));
    assert!(html.contains("x-on:keydown.escape=\"escape($event)\""));
    assert!(html.contains("x-on:keydown.tab=\"tab($event)\""));
    assert!(html.contains("x-on:click=\"toggle()\""));
    for (name, class) in [
        ("enter", "kxed-motion-pop-enter"),
        ("leave", "kxed-motion-pop-leave"),
    ] {
        assert!(
            panel.contains(&format!("x-transition:{name}=\"{class}\"")),
            "{html}"
        );
    }
    assert!(!panel.contains("x-transition:enter-start"), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert_eq!(html.matches("role=\"menuitem\"").count(), 2, "{html}");
    assert_eq!(
        html.matches("tabindex=\"-1\"").count(),
        3,
        "panel and both items: {html}"
    );
    assert_eq!(html.matches("role=\"none\"").count(), 2, "{html}");
    assert!(html.contains("data-livecell-click=\"archive\""));
    assert!(html.contains("href=\"/orders/7\""));
    assert!(html.contains("data-livecell-navigate"));
    assert!(
        html.contains("<!--kx:t-->Order actions<!--/kx:t--></button>"),
        "{html}"
    );
}

#[test]
fn custom_trigger_node_is_named_by_the_menu_label() {
    let html = Menu::make("Account")
        .trigger(SchemaNode::raw_html("<span class=\"avatar\">AL</span>"))
        .action(Action::make("logout").label("Sign out"))
        .render_to_string();
    let trigger = &html[html.find("<button").unwrap()..];
    assert_eq!(attribute(trigger, "aria-label"), Some("Account"));
    let classes = attribute(trigger, "class").expect("trigger classes");
    assert!(classes.starts_with("kxed-menu-trigger"), "{html}");
    assert!(!classes.contains("kxed-button"), "{html}");
    assert!(html.contains("<span class=\"avatar\">AL</span>"));
}

#[test]
fn menu_without_visible_items_renders_nothing() {
    let empty = Menu::make("More")
        .action(Action::make("delete").label("Delete").authorize(false))
        .divider()
        .group(
            "Danger",
            [MenuItem::action(Action::make("purge").visible(false))],
        )
        .render_to_string();
    assert_eq!(empty, "");
    let hidden = Menu::make("More")
        .visible(false)
        .action(Action::make("edit"))
        .render_to_string();
    assert_eq!(hidden, "");
}

#[test]
fn menu_ships_its_stylesheet() {
    let mut buf = crate::HtmlBuffer::new();
    let mut assets = crate::AssetCollector::new();
    let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
    sink.render(Menu::make("More").action(Action::make("edit")));
    assert!(!assets.finish().is_empty());
}
