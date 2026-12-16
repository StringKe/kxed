//! 位置默认：表格行内动作与页头动作区给没写变体、尺寸的按钮类控件默认值，显式写的照画；浮层面板与菜单项不继承所在位置。

use crate::sdui::panel::PageHeader;
use crate::sdui::*;
use serde_json::json;

/// 带 `data-probe` 的那个元素的开始标签。
fn tag<'a>(html: &'a str, probe: &str) -> &'a str {
    let at = html
        .find(&format!("data-probe=\"{probe}\""))
        .unwrap_or_else(|| panic!("no {probe}: {html}"));
    let start = html[..at].rfind('<').expect("tag start");
    let end = at + html[at..].find('>').expect("tag end");
    &html[start..=end]
}

fn popconfirm_actions(html: &str) -> &str {
    let at = html
        .find("kxed-popconfirm-actions")
        .unwrap_or_else(|| panic!("no popconfirm panel: {html}"));
    let end = at + html[at..].find("</div>").expect("panel end");
    &html[at..end]
}

#[tokio::test]
async fn row_actions_default_to_small_subtle_and_overlays_and_menu_items_do_not_inherit_it() {
    let mut state = TableState::new(
        "orders",
        std::sync::Arc::new(MemoryRecords::new(vec![json!({"id": 1, "note": "a"})])),
    );
    state.load().await;
    let errors = std::collections::BTreeMap::new();
    let store = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &store, &viewer, RenderOperation::Direct, true);
    let html = Table::make(&state)
        .column(TextColumn::make("note"))
        .row_action(
            Button::make("Plain")
                .action("plain")
                .extra_attribute("data-probe", "plain"),
        )
        .row_action(
            Button::make("Loud")
                .action("loud")
                .variant(Variant::Filled)
                .extra_attribute("data-probe", "loud"),
        )
        .row_action(
            Popconfirm::make("archive")
                .label("Archive")
                .extra_attribute("data-probe", "archive"),
        )
        .row_action(
            Menu::make("More")
                .extra_attribute("data-probe", "more")
                .action(
                    Action::make("hold")
                        .label("Hold")
                        .extra_attribute("data-probe", "hold"),
                ),
        )
        .row_action(
            ActionIcon::make("Edit", PreEscaped("<svg></svg>".to_string()))
                .action("edit")
                .extra_attribute("data-probe", "edit"),
        )
        .row_action(
            Menu::make("Options")
                .hidden_label()
                .icon(PreEscaped("<svg></svg>".to_string()))
                .extra_attribute("data-probe", "options")
                .action(Action::make("copy").label("Copy")),
        )
        .render_schema_to_string(&ctx);

    // 画成 ActionIcon 的控件在行内取 subtle sm（22px），与行内紧凑按钮等高。
    for probe in ["edit", "options"] {
        let tag = tag(&html, probe);
        assert!(tag.contains("kxed-action-icon"), "{probe}: {tag}");
        assert!(!tag.contains("class=\"kxed-button "), "{probe}: {tag}");
        assert!(tag.contains("kxed-button-subtle"), "{probe}: {tag}");
        assert!(tag.contains("data-kxed-size=\"sm\""), "{probe}: {tag}");
    }

    for probe in ["plain", "archive", "more"] {
        let tag = tag(&html, probe);
        assert!(tag.contains("kxed-button-subtle"), "{probe}: {tag}");
        assert!(
            tag.contains("data-kxed-size=\"compact-xs\""),
            "{probe}: {tag}"
        );
    }
    let loud = tag(&html, "loud");
    assert!(loud.contains("kxed-button-filled"), "{loud}");
    assert!(loud.contains("data-kxed-size=\"compact-xs\""), "{loud}");
    let hold = tag(&html, "hold");
    assert!(hold.contains("kxed-menu-item"), "{hold}");
    assert!(!hold.contains("kxed-button-"), "{hold}");
    let panel = popconfirm_actions(&html);
    assert!(panel.contains("kxed-button-default"), "{panel}");
    assert!(panel.contains("kxed-button-filled"), "{panel}");
    assert!(!panel.contains("kxed-button-subtle"), "{panel}");
}

#[test]
fn header_actions_default_to_default_variant_and_buttons_elsewhere_stay_filled() {
    let html = PageHeader::make("Orders")
        .action(
            Popconfirm::make("archive")
                .label("Archive")
                .extra_attribute("data-probe", "archive"),
        )
        .action(
            Action::make("create")
                .label("Create")
                .variant(Variant::Filled)
                .extra_attribute("data-probe", "create"),
        )
        .action(
            ActionIcon::make("Refresh", PreEscaped("<svg></svg>".to_string()))
                .extra_attribute("data-probe", "refresh"),
        )
        .render_to_string();
    let refresh = tag(&html, "refresh");
    assert!(refresh.contains("kxed-button-default"), "{refresh}");
    assert!(refresh.contains("data-kxed-size=\"input-sm\""), "{refresh}");
    let archive = tag(&html, "archive");
    assert!(archive.contains("kxed-button-default"), "{archive}");
    assert!(!archive.contains("data-kxed-size"), "{archive}");
    let create = tag(&html, "create");
    assert!(create.contains("kxed-button-filled"), "{create}");
    let panel = popconfirm_actions(&html);
    assert!(panel.contains("kxed-button-filled"), "{panel}");

    let free = Button::make("Free").render_to_string();
    assert!(free.contains("kxed-button-filled"), "{free}");
}
