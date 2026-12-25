use super::support::{Render, strip_kx_anchors, update};
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::table::{
    CheckboxColumn, ColumnOption, NumberInputColumn, SelectColumn, SelectFilter, Table,
    TableColumn, TableEvent, TextColumn, TextInputColumn, ToggleColumn,
};
use crate::sdui::{
    ClosureCtx, Color, ComponentEvent, ComponentOperation, OverlayPlacement, ProcedureUsage,
    SchemaComponentExt,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

fn call(target: &str) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"params": []}),
        operation: ComponentOperation::Call {
            params: Vec::new(),
            metadata: Value::Null,
        },
    }
}

async fn load_state(rows: Vec<serde_json::Value>) -> TableState {
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    state
}

#[tokio::test]
async fn toggle_column_labels_and_directional_confirm_render_csp_popconfirm() {
    let state = load_state(vec![
        json!({"id": 1, "active": true}),
        json!({"id": 2, "active": false}),
    ])
    .await;
    let render = Render::empty();
    let ctx = render.ctx();

    let directional = Table::make(&state)
        .column(
            ToggleColumn::make("active")
                .on_label("启用")
                .off_label("停用")
                .confirm_turn_off("确认停用？")
                .confirm_description("停用后将暂停投放")
                .confirm_color(Color::Warning)
                .confirm_placement(OverlayPlacement::Bottom),
        )
        .render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&directional);
    let html = strip_kx_anchors(&directional);

    assert!(html.contains("kxed-toggle-on\">启用</span>"), "{html}");
    assert!(html.contains("kxed-toggle-off\">停用</span>"), "{html}");
    assert_eq!(html.matches("kxed-popconfirm-panel").count(), 1, "{html}");
    assert!(html.contains("确认停用？"), "{html}");
    assert!(html.contains("停用后将暂停投放"), "{html}");
    assert!(html.contains("data-placement=\"bottom\""), "{html}");
    assert!(
        html.contains(
            "data-livecell-update=\"field:$table.orders.$edit.active:1\" data-livecell-update-value=\"false\""
        ),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-model=\"field:$table.orders.$edit.active:2\""),
        "{html}"
    );

    let plain = strip_kx_anchors(
        &Table::make(&state)
            .column(ToggleColumn::make("active").without_labels())
            .render_schema_to_string(&ctx),
    );
    assert!(!plain.contains("kxed-toggle-on"), "{plain}");
    assert!(!plain.contains("kxed-toggle-off"), "{plain}");
}

#[tokio::test]
async fn select_column_supports_dynamic_options_and_value_colors() {
    let state = load_state(vec![
        json!({"id": 1, "status": "open", "allowed": ["open", "paused"]}),
        json!({"id": 2, "status": "closed", "allowed": ["closed"]}),
    ])
    .await;
    let render = Render::empty();
    let ctx = render.ctx();

    let table = Table::make(&state).column(
        SelectColumn::make("status")
            .options_with(|row| {
                row.get("allowed")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.as_str())
                    .map(|code| ColumnOption::new(code.to_string(), code.to_uppercase()))
                    .collect()
            })
            .color_for("open", Color::Success)
            .colors([("closed", Color::Danger)]),
    );

    let html = strip_kx_anchors(&table.render_schema_to_string(&ctx));
    assert!(
        html.contains("kxed-select-trigger kxed-color-success"),
        "{html}"
    );
    assert!(
        html.contains("kxed-select-trigger kxed-color-danger"),
        "{html}"
    );
    assert!(html.contains("data-kxed-value=\"paused\""), "{html}");

    assert!(
        table
            .edit(
                &ctx,
                &update(&state.edit_target("status", "1"), json!("paused"))
            )
            .is_some()
    );
    assert!(
        table
            .edit(
                &ctx,
                &update(&state.edit_target("status", "1"), json!("closed"))
            )
            .is_none()
    );
    assert!(
        table
            .edit(
                &ctx,
                &update(&state.edit_target("status", "2"), json!("open"))
            )
            .is_none()
    );
}

#[tokio::test]
async fn text_and_number_input_columns_validate_bounds_and_row_editability() {
    let state = load_state(vec![
        json!({"id": 1, "note": "ok", "qty": 5, "locked": false}),
        json!({"id": 2, "note": "frozen", "qty": 10, "locked": true}),
    ])
    .await;
    let render = Render::empty();
    let ctx = render.ctx();

    let table = Table::make(&state)
        .row_editable_if(|row: &ClosureCtx<'_>| row.get("locked") != Some(&json!(true)))
        .column_editable_if(|col, _| col != "frozen_col")
        .column(
            TextInputColumn::make("note")
                .placeholder("填写备注")
                .min("1")
                .max("20")
                .step("1")
                .commit_on_change(),
        )
        .column(
            NumberInputColumn::make("qty")
                .integer()
                .min(1.0)
                .max(100.0)
                .placeholder("数量")
                .prefix("×")
                .suffix("件"),
        )
        .column(crate::sdui::NumberInputColumn::make("budget").debounce(Duration::from_millis(250)))
        .column(TextInputColumn::make("frozen_col"))
        .column(CheckboxColumn::make("locked"));

    let html = strip_kx_anchors(&table.render_schema_to_string(&ctx));
    assert!(html.contains("placeholder=\"填写备注\""), "{html}");
    assert!(html.contains("data-livecell-events=\"change\""), "{html}");
    assert!(html.contains("data-livecell-debounce=\"0\""), "{html}");
    assert!(html.contains("data-livecell-debounce=\"250\""), "{html}");
    assert!(html.contains("kxed-table-number-input"), "{html}");
    assert!(html.contains("text-align:end"), "{html}");
    assert!(html.contains("type=\"number\""), "{html}");
    assert!(html.contains("kxed-table-number-input-wrap"), "{html}");
    assert!(html.contains(">×</span>"), "{html}");
    assert!(html.contains(">件</span>"), "{html}");

    assert!(
        table
            .edit(&ctx, &update(&state.edit_target("qty", "1"), json!(42)))
            .is_some()
    );
    assert!(
        table
            .edit(&ctx, &update(&state.edit_target("qty", "1"), json!("42")))
            .is_some()
    );
    assert!(
        table
            .edit(&ctx, &update(&state.edit_target("qty", "1"), json!(1.5)))
            .is_none()
    );
    assert!(
        table
            .edit(&ctx, &update(&state.edit_target("qty", "1"), json!(0)))
            .is_none()
    );
    assert!(
        table
            .edit(&ctx, &update(&state.edit_target("qty", "1"), json!(101)))
            .is_none()
    );
    assert!(
        table
            .edit(&ctx, &update(&state.edit_target("qty", "1"), json!("abc")))
            .is_none()
    );
    assert!(
        table
            .edit(&ctx, &update(&state.edit_target("qty", "2"), json!(42)))
            .is_none()
    );
    assert!(
        table
            .edit(
                &ctx,
                &update(&state.edit_target("locked", "2"), json!(false))
            )
            .is_none()
    );
    assert!(
        table
            .edit(
                &ctx,
                &update(&state.edit_target("frozen_col", "1"), json!("x")),
            )
            .is_none()
    );
}

#[tokio::test]
async fn inline_action_and_procedure_record_write_usage() {
    let col = ToggleColumn::make("active")
        .inline_action("toggle_active")
        .run("orders.toggle");
    assert_eq!(TableColumn::inline_action(&col), Some("toggle_active"));
    assert_eq!(TableColumn::inline_procedure(&col), Some("orders.toggle"));

    let num = NumberInputColumn::make("qty")
        .inline_action("set_qty")
        .run("orders.set_qty");
    assert_eq!(TableColumn::inline_action(&num), Some("set_qty"));
    assert_eq!(TableColumn::inline_procedure(&num), Some("orders.set_qty"));
    let _ = ProcedureUsage::Write;
}

#[tokio::test]
async fn display_columns_support_quick_filter_and_cell_actions() {
    let state = load_state(vec![
        json!({"id": 1, "status": "open", "code": "A-1", "empty": ""}),
    ])
    .await;
    let build = |s: &TableState| {
        Table::make(s)
            .filter(SelectFilter::make("status"))
            .record_url(|ctx: &ClosureCtx<'_>| format!("/orders/{}", ctx.get("id").unwrap()))
            .column(TextColumn::make("status").quick_filter())
            .column(
                TextColumn::make("code").filter_link_value("status", |ctx: &ClosureCtx<'_>| {
                    ctx.get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                }),
            )
            .column(TextColumn::make("empty").quick_filter())
            .column(TextColumn::make("id").action("inspect_order"))
            .column(
                TextColumn::make("code")
                    .label("CustomArgs")
                    .action("open_code")
                    .action_arguments(|ctx: &ClosureCtx<'_>| {
                        vec![
                            json!("code"),
                            ctx.get("code").cloned().unwrap_or(json!(null)),
                        ]
                    }),
            )
            .column(
                TextColumn::make("status")
                    .label("Explicit")
                    .url("/fixed")
                    .quick_filter(),
            )
    };

    let render = Render::empty();
    let disallowed_html = strip_kx_anchors(&build(&state).render_schema_to_string(&render.ctx()));
    assert!(
        !disallowed_html.contains("kxed-table-filter-link"),
        "未声明 capabilities 时不渲染快捷筛选链接: {disallowed_html}"
    );

    let caps = build(&state).capabilities();
    let mut state = state.declare(caps);
    state.read_location("/orders", Some("orders_page=3"));
    state.load().await;

    let html = strip_kx_anchors(&build(&state).render_schema_to_string(&render.ctx()));
    assert_eq!(html.matches("kxed-table-filter-link").count(), 2, "{html}");
    assert!(
        html.contains("class=\"kxed-link kxed-table-filter-link\" tabindex=\"-1\" data-livecell-navigate=\"\" href=\"/orders?orders_f_status=open\""),
        "{html}"
    );
    assert!(
        html.contains(
            "data-livecell-click=\"inspect_order\" data-livecell-params=\"[&quot;1&quot;]\""
        ),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-click=\"open_code\" data-livecell-params=\"[&quot;code&quot;,&quot;A-1&quot;]\""),
        "{html}"
    );
    assert!(html.contains("href=\"/fixed\""), "{html}");
}

#[tokio::test]
async fn query_layout_puts_refresh_in_the_form_actions_instead_of_the_toolbar() {
    let state = load_state(vec![json!({"id": 1, "name": "Ada"})]).await;
    let render = Render::empty();
    let html = strip_kx_anchors(
        &Table::make(&state)
            .refreshable()
            .column(TextColumn::make("name"))
            .filter(SelectFilter::make("team").label("Team"))
            .filters_layout(crate::sdui::table::FiltersLayout::Query)
            .render_schema_to_string(&render.ctx()),
    );
    let reload = format!("data-livecell-click=\"{}\"", state.reload_action());
    assert_eq!(html.matches(&reload).count(), 1, "{html}");
    let actions = html.find("kxed-query-filter-actions").expect("actions");
    let toolbar = html.find("kxed-table-toolbar-options").expect("options");
    assert!(html.find(&reload).unwrap() > actions, "{html}");
    assert!(!html[toolbar..].contains(&reload), "{html}");
}

#[tokio::test]
async fn toolbar_refreshable_renders_reload_button_and_triggers_reload() {
    let mut state = load_state(vec![json!({"id": 1, "name": "Ada"})]).await;
    let zh = crate::sdui::i18n::Locale::parse("zh-CN").unwrap();
    let page = crate::sdui::RenderCtx::new("p", 0).with_locale(&zh, None);
    let ctx = ClosureCtx::empty().with_page_language(page);

    let html = strip_kx_anchors(
        &Table::make(&state)
            .refreshable()
            .column(TextColumn::make("name"))
            .render_schema_to_string(&ctx),
    );
    assert!(
        html.contains(&format!(
            "data-livecell-click=\"{}\"",
            state.reload_action()
        )),
        "{html}"
    );
    assert!(html.contains(">刷新</button>"), "{html}");
    assert_eq!(
        state.apply_event(&call(&state.reload_action())),
        TableEvent::Reload
    );
}
