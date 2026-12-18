use super::attribute;
use crate::sdui::menu::{Menu, MenuItem};
use crate::sdui::{Action, Link, Popconfirm, PreEscaped};
use serde_json::json;

#[test]
fn action_items_keep_their_own_visibility_authorization_and_disabled_state() {
    let html = Menu::make("More")
        .action(Action::make("edit").label("Edit"))
        .action(Action::make("hide").label("Hide").visible(false))
        .action(Action::make("purge").label("Purge").authorize(false))
        .action(Action::make("lock").label("Lock").disabled())
        .render_to_string();
    assert!(html.contains("data-livecell-click=\"edit\""));
    assert!(!html.contains("data-livecell-click=\"hide\""));
    assert!(!html.contains("data-livecell-click=\"purge\""));
    assert_eq!(html.matches("role=\"menuitem\"").count(), 2, "{html}");
    let lock = &html[html.rfind("<button").unwrap()..];
    assert!(lock.contains(" disabled"), "{html}");
    assert!(lock.contains("data-livecell-click=\"lock\""));
}

#[test]
fn disabled_link_items_stay_menuitems_without_a_target() {
    let html = Menu::make("More")
        .item(MenuItem::link(
            Link::make("Invoice", "/orders/7/invoice").disabled(),
        ))
        .render_to_string();
    let item = &html[html.rfind("<a").unwrap()..];
    assert!(item.contains("role=\"menuitem\""), "{html}");
    assert!(item.contains("aria-disabled=\"true\""), "{html}");
    assert!(!item.contains("href="), "{html}");
    assert!(!item.contains("data-livecell-navigate"), "{html}");
}

#[test]
fn confirmed_action_item_renders_its_modal_and_stays_a_menuitem() {
    let menu = Menu::make("More").action(
        Action::make("deleteOrder")
            .label("Delete")
            .key("delete-7")
            .requires_confirmation()
            .modal_heading("Delete order 7?"),
    );
    let html = crate::sdui::actions::modal_testing::render_open(&menu, &["delete-7"]);
    assert!(html.contains("class=\"kxed-action\""), "{html}");
    assert!(html.contains("class=\"kxed-modal\""), "{html}");
    assert!(html.contains("role=\"dialog\""));
    assert!(html.contains("Delete order 7?"));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    let item = &html[html.find("role=\"menuitem\"").unwrap()..];
    assert!(item.contains("x-ref=\"kxedActionTrigger\""), "{html}");
    assert!(html.contains("x-on:click=\"select($event)\""), "{html}");
}

#[test]
fn popconfirm_item_confirms_inside_the_menu_and_closes_it_after_success() {
    let html = Menu::make("More")
        .key("row-7")
        .item(
            MenuItem::popconfirm(
                Popconfirm::make("deleteOrder")
                    .label("Delete")
                    .key("delete-7")
                    .arguments([json!(7)])
                    .title("Delete order 7?"),
            )
            .danger(),
        )
        .item(MenuItem::popconfirm(
            Popconfirm::make("purge").authorize(false),
        ))
        .render_to_string();
    assert_eq!(html.matches("role=\"menuitem\"").count(), 1, "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(!html.contains("popconfirm:purge"), "{html}");
    let item = html.find("role=\"menuitem\"").unwrap();
    let start = html[..item].rfind("<button").unwrap();
    let trigger = &html[start..start + html[start..].find("</button>").unwrap()];
    assert!(!trigger.contains("data-livecell-click"), "{html}");
    assert_eq!(attribute(trigger, "aria-haspopup"), Some("dialog"));
    let class = attribute(trigger, "class").unwrap();
    assert!(class.contains("kxed-menu-item"), "{html}");
    assert!(class.contains("kxed-color-danger"), "{html}");
    let panel = html
        .find("role=\"alertdialog\"")
        .expect("confirmation panel");
    let call = html
        .find("data-livecell-click=\"deleteOrder\"")
        .expect("confirm call");
    assert!(call > panel, "{html}");
    assert!(html.contains("Delete order 7?"));
    // 菜单行收起菜单，Popconfirm 自己收起面板，两处各听一次同一动作的完成事件。
    assert_eq!(
        html.matches(
            "x-on:kxed:message-completed.dot.window=\"completed($event, &quot;deleteOrder&quot;)\""
        )
        .count(),
        2,
        "{html}"
    );
}

#[test]
fn danger_links_shortcuts_groups_and_dividers() {
    let html = Menu::make("More")
        .divider()
        .group(
            "Order",
            [
                MenuItem::action(Action::make("duplicate").label("Duplicate"))
                    .shortcut("Control+D"),
                MenuItem::link(Link::make("Invoice", "/orders/7/invoice")),
            ],
        )
        .divider()
        .item(MenuItem::action(Action::make("hidden").visible(false)))
        .divider()
        .item(MenuItem::action(Action::make("delete").label("Delete")).danger())
        .divider()
        .render_to_string();
    assert_eq!(html.matches("role=\"separator\"").count(), 1, "{html}");
    let group = &html[html.find("role=\"group\"").unwrap()..];
    let heading = attribute(group, "aria-labelledby").expect("group label");
    assert!(html.contains(&format!("id=\"{heading}\"")), "{html}");
    assert!(
        html.contains("<!--kx:t-->Order<!--/kx:t--></div>"),
        "{html}"
    );
    assert!(html.contains("aria-keyshortcuts=\"Control+D\""));
    let shortcut = "<kbd class=\"kxed-menu-shortcut\" aria-hidden=\"true\"><!--kx:t-->Control+D<!--/kx:t--></kbd>";
    assert!(html.contains(shortcut), "{html}");
    assert!(html.contains("data-shortcut"));
    let delete = &html[..html.find("data-livecell-click=\"delete\"").unwrap()];
    let delete = &delete[delete.rfind("<button").unwrap()..];
    assert!(
        attribute(delete, "class")
            .unwrap()
            .contains("kxed-color-danger"),
        "{html}"
    );
    assert!(html.contains("href=\"/orders/7/invoice\""));
    let link = &html[html.find("<a ").unwrap()..];
    assert!(link.contains("role=\"menuitem\""), "{html}");
}

#[test]
fn submenu_is_a_menuitem_that_owns_a_nested_menu() {
    let html = Menu::make("More")
        .key("row")
        .submenu(
            "Move to",
            [
                MenuItem::action(Action::make("moveInbox").label("Inbox")),
                MenuItem::action(Action::make("moveArchive").label("Archive")),
            ],
        )
        .render_to_string();
    crate::sdui::csp_subset::assert_csp_subset(&html);
    let trigger = &html[html.find("kxed-menu-subtrigger").unwrap()..];
    assert_eq!(attribute(trigger, "role"), Some("menuitem"));
    assert_eq!(attribute(trigger, "aria-haspopup"), Some("menu"));
    let controls = attribute(trigger, "aria-controls").expect("submenu id");
    assert!(html.contains(&format!("id=\"{controls}\"")));
    assert!(trigger.contains("x-on:keydown.arrow-right.prevent="));
    assert_eq!(html.matches("role=\"menu\"").count(), 2, "{html}");
    assert!(html.contains("x-show=\"sub\""));
    assert!(html.contains("x-on:keydown.arrow-left="));
    assert!(html.contains("x-on:mouseenter=\"sub=true\""));
    assert_eq!(html.matches("role=\"menuitem\"").count(), 3, "{html}");

    let empty = Menu::make("More")
        .action(Action::make("edit"))
        .submenu(
            "Move to",
            [MenuItem::action(Action::make("moveInbox").authorize(false))],
        )
        .item(MenuItem::submenu("Tags", []).icon(PreEscaped("#".to_string())))
        .render_to_string();
    assert!(!empty.contains("kxed-menu-subtrigger"), "{empty}");
}

#[test]
fn danger_actions_get_an_automatic_divider_after_regular_items() {
    let html = Menu::make("More")
        .action(Action::make("edit").label("Edit"))
        .action(
            Action::make("disable")
                .label("Disable")
                .color(crate::sdui::Color::Danger),
        )
        .action(
            Action::make("delete")
                .label("Delete")
                .color(crate::sdui::Color::Danger),
        )
        .render_to_string();
    assert_eq!(html.matches("kxed-menu-divider").count(), 1, "{html}");
    let edit_pos = html.find(">Edit<").expect("edit item");
    let divider_pos = html.find("kxed-menu-divider").expect("divider");
    let disable_pos = html.find(">Disable<").expect("disable item");
    let delete_pos = html.find(">Delete<").expect("delete item");
    assert!(
        edit_pos < divider_pos && divider_pos < disable_pos && disable_pos < delete_pos,
        "{html}"
    );

    let danger_only = Menu::make("More")
        .action(
            Action::make("delete")
                .label("Delete")
                .color(crate::sdui::Color::Danger),
        )
        .render_to_string();
    assert_eq!(
        danger_only.matches("kxed-menu-divider").count(),
        0,
        "danger item as first entry should not get a leading divider: {danger_only}"
    );

    let with_popconfirm = Menu::make("More")
        .action(Action::make("edit").label("Edit"))
        .popconfirm(
            crate::sdui::Popconfirm::make("delete")
                .label("Delete")
                .color(crate::sdui::Color::Danger),
        )
        .render_to_string();
    assert_eq!(
        with_popconfirm.matches("kxed-menu-divider").count(),
        1,
        "danger popconfirm after regular action should get an automatic divider: {with_popconfirm}"
    );
}

/// 分组只看菜单项自己的颜色：橙色项即使带确认（确认键缺省红色）也留在分隔线之前，分隔线只出现在红色项前。
#[test]
fn confirmed_warning_items_stay_above_the_danger_divider() {
    use crate::sdui::Color;
    for color in [Color::Primary, Color::Warning, Color::Info] {
        for confirm in [None, Some(Color::Warning), Some(Color::Primary)] {
            let make = |name: &'static str, label: &'static str, tone: Color| {
                let item = crate::sdui::Popconfirm::make(name).label(label).color(tone);
                if let Some(color) = confirm {
                    item.confirm_color(color)
                } else {
                    item
                }
            };
            let html = Menu::make("More")
                .action(Action::make("probe").label("Probe"))
                .popconfirm(make("disable", "Disable", color))
                .popconfirm(make("delete", "Delete", Color::Danger))
                .render_to_string();
            assert_eq!(html.matches("kxed-menu-divider").count(), 1, "{html}");
            let disable = html.find(">Disable<").expect("disable item");
            let divider = html.find("kxed-menu-divider").expect("divider");
            let delete = html.find(">Delete<").expect("delete item");
            assert!(disable < divider && divider < delete, "{html}");
        }
    }
}

/// 菜单里的确认气泡落在菜单项正下方（菜单面板在确认期间隐藏），与弹窗、气泡的按钮同一档。
#[test]
fn popconfirm_items_open_below_and_share_the_modal_button_size() {
    let html = Menu::make("More")
        .item(MenuItem::popconfirm(
            Popconfirm::make("deleteOrder")
                .label("Delete")
                .placement(crate::sdui::OverlayPlacement::Start),
        ))
        .render_to_string();
    let panel = &html[html.find("role=\"alertdialog\"").unwrap()..];
    assert!(
        html.contains(
            "class=\"kxed-overlay-panel kxed-popconfirm-panel\" data-placement=\"bottom\""
        ),
        "{html}"
    );
    assert!(!panel.contains("data-kxed-size"), "{panel}");
}

#[test]
fn modal_items_open_on_the_first_control_not_the_panel() {
    let html = Menu::make("More")
        .action(
            Action::make("rotate")
                .label("Rotate")
                .requires_confirmation(),
        )
        .render_to_string();
    assert!(
        html.contains("x-on:click=\"show(&#39;entry&#39;)\""),
        "{html}"
    );
}

#[test]
fn danger_divider_separates_exactly_one_boundary_across_menu_sizes() {
    for regular in 0..=3 {
        for danger in 0..=3 {
            let mut menu = Menu::make("More");
            for i in 0..regular {
                menu = menu.action(Action::make(format!("edit{i}")).label(format!("Edit {i}")));
            }
            for i in 0..danger {
                menu = menu.action(
                    Action::make(format!("remove{i}"))
                        .label(format!("Remove {i}"))
                        .color(crate::sdui::Color::Danger),
                );
            }
            let html = menu.render_to_string();
            let divider = "kxed-menu-divider";
            assert_eq!(
                html.matches(divider).count(),
                usize::from(regular > 0 && danger > 0),
                "{html}"
            );
            if let Some((before, after)) = html.split_once(divider) {
                assert!(before.contains(&format!("Edit {}", regular - 1)), "{html}");
                assert!(after.contains("Remove 0"), "{html}");
                assert!(!before.contains("Remove 0"), "{html}");
            }
        }
    }
}
