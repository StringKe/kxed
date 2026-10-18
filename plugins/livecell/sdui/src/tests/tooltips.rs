//! 组件库的悬停说明只有 SDUI Tooltip 一种：每个收说明文字的公开 builder 渲染出 `role="tooltip"` 面板，
//! 不写原生 `title`。新组件加了说明 builder 就在这里登记一行；原生 `title` 只留给 `<option>` 与 SVG 图形，
//! 判据见 SDUI.md 的「反馈」。

use crate::*;
use serde_json::json;

fn assert_sdui_tooltip(html: &str, text: &str) {
    assert!(!html.contains(" title="), "native title: {html}");
    assert!(html.contains("role=\"tooltip\""), "no SDUI Tooltip: {html}");
    assert!(
        html.contains(&format!(">{text}</span>")),
        "missing text: {html}"
    );
    assert!(
        html.contains("aria-describedby=\"kxed-tooltip-"),
        "nothing described: {html}"
    );
    crate::csp_subset::assert_csp_subset(html);
}

fn schema(component: impl SchemaComponent) -> String {
    component.render_schema(&ClosureCtx::empty()).into_string()
}

#[test]
fn every_action_shaped_component_explains_itself_through_the_sdui_tooltip() {
    let more = || Action::make("archive").label("Archive");
    let rendered = [
        Button::make("Delete").tooltip("Explain").render(),
        Link::make("Docs", "/docs").tooltip("Explain").render(),
        Action::make("save").tooltip("Explain").render(),
        Action::make("rename")
            .tooltip("Explain")
            .modal(Modal::make("Rename"))
            .render(),
        ActionGroup::make([more()])
            .label("More")
            .tooltip("Explain")
            .dropdown(true)
            .render(),
        Menu::make("More")
            .tooltip("Explain")
            .items([MenuItem::action(more())])
            .render(),
        UserMenu::make("Ada")
            .tooltip("Explain")
            .link(Link::make("Profile", "/me"))
            .render(),
        TenantSwitcher::make([TenantChoice::new("acme", "Acme")])
            .tooltip("Explain")
            .render(),
    ];
    for html in rendered {
        assert_sdui_tooltip(&html.into_string(), "Explain");
    }
    assert_sdui_tooltip(&schema(Popover::make("Help").tooltip("Explain")), "Explain");
    assert_sdui_tooltip(
        &schema(
            Popconfirm::make("delete")
                .label("Delete")
                .tooltip("Explain"),
        ),
        "Explain",
    );
}

#[test]
fn fields_media_entries_and_navigation_explain_themselves_through_the_sdui_tooltip() {
    assert_sdui_tooltip(
        &TextInput::make("motto")
            .tooltip("Explain")
            .render()
            .into_string(),
        "Explain",
    );
    assert_sdui_tooltip(
        &Checkbox::make("terms")
            .tooltip("Explain")
            .render()
            .into_string(),
        "Explain",
    );
    assert_sdui_tooltip(
        &schema(
            ToggleButtons::make("state")
                .options([ToggleButtonOption::new("open", "Open")])
                .tooltips([("open", "Explain")]),
        ),
        "Explain",
    );
    let group = AvatarGroup::make()
        .avatars([Avatar::make("Ada"), Avatar::make("Bob")])
        .max(1)
        .render()
        .into_string();
    assert_sdui_tooltip(&group, "+1 more: Bob");
    let entry = Infolist::make(json!({"email": "a@b.c"}))
        .entry(TextEntry::make("email").tooltip("Explain"))
        .render()
        .into_string();
    assert_sdui_tooltip(&entry, "Explain");
    let navigation = Navigation::new()
        .items([NavigationItem::make("Orders", "/orders")
            .badge(NavigationBadge::make("3").tooltip("Explain"))])
        .resolve_public("/");
    let html =
        crate::panel::navigation::render_navigation(&navigation, &ClosureCtx::empty(), "Main")
            .into_string();
    assert_sdui_tooltip(&html, "Explain");
}

#[tokio::test]
async fn table_cells_explain_truncated_values_and_column_tooltips_through_the_sdui_tooltip() {
    let rows = vec![json!({"id": 1, "note": "a long note that gets cut"})];
    let mut state = TableState::new("notes", std::sync::Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let errors = std::collections::BTreeMap::new();
    let store = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &store, &viewer, RenderOperation::Direct, true);
    let truncated = Table::make(&state)
        .column(TextColumn::make("note").limit(6))
        .selectable()
        .render_schema(&ctx)
        .into_string();
    assert_sdui_tooltip(&truncated, "a long note that gets cut");
    let explained = Table::make(&state)
        .column(TextColumn::make("note").tooltip("Explain"))
        .render_schema(&ctx)
        .into_string();
    assert_sdui_tooltip(&explained, "Explain");
}
