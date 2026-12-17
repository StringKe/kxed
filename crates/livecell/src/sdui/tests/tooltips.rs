//! 组件库的悬停说明只有 SDUI Tooltip 一种：每个收说明文字的公开 builder 渲染出 `role="tooltip"` 面板，不写原生 `title`。新组件加了说明 builder 就在这里登记一行；原生 `title` 只留给 `<option>` 与 SVG 图形，判据见 SDUI.md 的「反馈」。

use crate::sdui::*;
use serde_json::json;

fn assert_sdui_tooltip(html: &str, text: &str) {
    assert!(!html.contains(" title="), "native title: {html}");
    let escaped = kxed_utils::text::escape_html_attr(text);
    let is_inline = html.contains(&format!("data-kxed-tooltip-text=\"{escaped}\""));
    let is_panel = html.contains("role=\"tooltip\"")
        && (html.contains(&format!(">{text}</span>"))
            || html.contains(&format!(
                "<!--kx:t-->{text}<!--/kx:t--><!--/kx:b:3--></span>"
            ))
            || html.contains(&format!("<!--kx:t-->{text}<!--/kx:t--></span>"))
            || html.contains(&format!(
                "<!--kx:t-->{text}<!--/kx:t--><!--/kx:b:0--><!--/kx:t--><span class=\"kxed-tooltip-arrow\""
            )))
        && html.contains("aria-describedby=\"kxed-tooltip-");
    assert!(is_inline || is_panel, "no SDUI Tooltip for {text}: {html}");
    crate::sdui::csp_subset::assert_csp_subset(html);
}

fn schema(component: impl SchemaComponent) -> String {
    component.render_schema_to_string(&ClosureCtx::empty())
}

#[test]
fn every_action_shaped_component_explains_itself_through_the_sdui_tooltip() {
    let more = || Action::make("archive").label("Archive");
    let rendered = [
        Button::make("Delete").tooltip("Explain").render_to_string(),
        Link::make("Docs", "/docs")
            .tooltip("Explain")
            .render_to_string(),
        Action::make("save").tooltip("Explain").render_to_string(),
        Action::make("rename")
            .tooltip("Explain")
            .modal(Modal::make("Rename"))
            .render_to_string(),
        ActionGroup::make([more()])
            .label("More")
            .tooltip("Explain")
            .render_to_string(),
        Menu::make("More")
            .tooltip("Explain")
            .items([MenuItem::action(more())])
            .render_to_string(),
        UserMenu::make("Ada")
            .tooltip("Explain")
            .link(Link::make("Profile", "/me"))
            .render_to_string(),
        TenantSwitcher::make([TenantChoice::new("acme", "Acme")])
            .tooltip("Explain")
            .render_to_string(),
    ];
    for html in rendered {
        assert_sdui_tooltip(&html, "Explain");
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
            .render_to_string(),
        "Explain",
    );
    assert_sdui_tooltip(
        &Checkbox::make("terms")
            .tooltip("Explain")
            .render_to_string(),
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
        .render_to_string();
    assert_sdui_tooltip(&group, "+1 more: Bob");
    let entry = Infolist::make(json!({"email": "a@b.c"}))
        .entry(TextEntry::make("email").tooltip("Explain"))
        .render_to_string();
    assert_sdui_tooltip(&entry, "Explain");
    let navigation = Navigation::new()
        .items([NavigationItem::make("Orders", "/orders")
            .badge(NavigationBadge::make("3").tooltip("Explain"))])
        .resolve_public("/");
    let html = render_to_string(|sink| {
        crate::sdui::panel::navigation::render_navigation(
            &navigation,
            &ClosureCtx::empty(),
            "Main",
            sink,
        );
    });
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
        .render_schema_to_string(&ctx);
    assert_sdui_tooltip(&truncated, "a long note that gets cut");
    let explained = Table::make(&state)
        .column(TextColumn::make("note").tooltip("Explain"))
        .render_schema_to_string(&ctx);
    assert_sdui_tooltip(&explained, "Explain");
}

fn duplicate_ids(html: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut duplicates = Vec::new();
    for chunk in html.split(" id=\"").skip(1) {
        let id = chunk.split('"').next().unwrap_or_default().to_string();
        if !seen.insert(id.clone()) {
            duplicates.push(id);
        }
    }
    duplicates
}

#[test]
fn a_page_with_two_avatar_groups_calendars_and_editor_toolbars_has_no_duplicate_ids() {
    let mut page = String::new();
    for (visible, date, rich, markdown) in [
        ("Ada", "starts", "body", "notes"),
        ("Eve", "ends", "summary", "remarks"),
    ] {
        let group = AvatarGroup::make()
            .avatars([Avatar::make(visible), Avatar::make("Bob")])
            .max(1);
        page.push_str(&group.render_to_string());
        page.push_str(&DatePicker::make(date).render_to_string());
        page.push_str(&RichText::make(rich).render_to_string());
        page.push_str(&MarkdownEditor::make(markdown).render_to_string());
    }
    assert_eq!(
        page.matches("data-kxed-tooltip-text=\"+1 more: Bob\"")
            .count(),
        2,
        "{page}"
    );
    assert!(
        page.matches("data-kxed-tooltip-text=").count() >= 8,
        "{page}"
    );
    assert_eq!(duplicate_ids(&page), Vec::<String>::new(), "{page}");
    for chunk in page.split("aria-describedby=\"kxed-tooltip-").skip(1) {
        let id = chunk.split('"').next().unwrap_or_default();
        let panel = format!(" id=\"kxed-tooltip-{id}\"");
        assert_eq!(page.matches(&panel).count(), 1, "{id}: {page}");
    }
}

#[tokio::test]
async fn a_page_repeating_one_explanation_across_rows_tables_and_entries_has_no_duplicate_ids() {
    let rows = || {
        vec![
            json!({"id": 1, "note": "same long note", "status": "open"}),
            json!({"id": 2, "note": "same long note", "status": "open"}),
            json!({"id": 3, "note": "other long note", "status": "done"}),
        ]
    };
    let errors = std::collections::BTreeMap::new();
    let store = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &store, &viewer, RenderOperation::Direct, true);
    let mut page = String::new();
    for name in ["notes", "archive"] {
        let mut state = TableState::new(name, std::sync::Arc::new(MemoryRecords::new(rows())));
        state.load().await;
        let table = Table::make(&state)
            .column(TextColumn::make("note").limit(4))
            .column(TextColumn::make("status").tooltip("Explain"))
            .selectable()
            .row_actions([Button::make("Edit")
                .action("edit")
                .tooltip("Explain")
                .arguments(|ctx: &ClosureCtx| vec![ctx.get("id").cloned().unwrap_or_default()])]);
        page.push_str(&table.render_schema_to_string(&ctx));
    }
    let entries = Infolist::make(json!({"email": "a@b.c", "phone": "1"}))
        .entry(TextEntry::make("email").tooltip("Explain"))
        .entry(TextEntry::make("phone").tooltip("Explain"))
        .render_to_string();
    page.push_str(&entries);
    let tooltip_count =
        page.matches("role=\"tooltip\"").count() + page.matches("data-kxed-tooltip-text=").count();
    assert!(tooltip_count >= 20, "{tooltip_count}: {page}");
    assert_eq!(duplicate_ids(&page), Vec::<String>::new(), "{page}");
    crate::sdui::csp_subset::assert_csp_subset(&page);
}
