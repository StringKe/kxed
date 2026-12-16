use super::support::{update, Render};
use crate::sdui::table::column::ColumnFixed;
use crate::sdui::table::query::{SortDirection, TableCapabilities, TableQuery, TableSort};
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::table::{NumberColumn, Table, TextColumn};
use crate::sdui::{Button, ComponentEvent, ComponentOperation, SchemaComponentExt};
use serde_json::{json, Value};
use std::sync::Arc;

fn sample_rows() -> Vec<Value> {
    vec![
        json!({"id": 1, "team": "Alpha", "score": 10, "name": "Zoe", "note": "long note"}),
        json!({"id": 2, "team": "Beta", "score": 30, "name": "Amy", "note": "short"}),
        json!({"id": 3, "team": "Alpha", "score": 30, "name": "Bob", "note": "memo"}),
        json!({"id": 4, "team": "Alpha", "score": 30, "name": "Cal", "note": "memo 2"}),
    ]
}

fn call(target: &str, params: Value) -> ComponentEvent {
    let params = params.as_array().cloned().unwrap_or_default();
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"params": params}),
        operation: ComponentOperation::Call {
            params,
            metadata: json!({}),
        },
    }
}

async fn make_state(query: Option<&str>, capabilities: TableCapabilities) -> TableState {
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())))
        .with_defaults(TableQuery::new().with_per_page(10))
        .declare(capabilities);
    state.read_location("/orders", query);
    state.load().await;
    state
}

fn render_html(table: Table) -> String {
    super::support::strip_kx_anchors(&table.render_schema_to_string(&Render::empty().ctx()))
}

#[tokio::test]
async fn wide_table_scroll_wrap_min_width_and_resizable_handles() {
    let state = make_state(None, TableCapabilities::new()).await;
    let narrow = render_html(
        Table::make(&state)
            .column(TextColumn::make("name").min_width("140"))
            .column(TextColumn::make("note").wrap().min_width("12rem"))
            .column(TextColumn::make("team").without_resizable()),
    );
    assert!(!narrow.contains("data-overflow=\"auto\""), "{narrow}");
    assert!(narrow.contains("min-width:140px"), "{narrow}");
    assert!(narrow.contains("min-width:12rem"), "{narrow}");
    assert!(narrow.contains("data-wrap=\"true\""), "{narrow}");
    assert!(narrow.contains("data-kxed-col-resize=\"name\""), "{narrow}");
    assert!(narrow.contains("data-kxed-col-resize=\"note\""), "{narrow}");
    // 拖动柄是带名称、可聚焦的 separator，键盘用户用方向键调宽。
    assert!(
        narrow.contains("role=\"separator\" aria-orientation=\"vertical\" tabindex=\"0\" aria-label=\"Resize column: Name\""),
        "{narrow}"
    );
    assert!(
        !narrow.contains("kxed-col-resize-handle\" data-kxed-col-resize=\"name\" aria-hidden"),
        "{narrow}"
    );
    assert!(
        !narrow.contains("data-kxed-col-resize=\"team\""),
        "{narrow}"
    );

    let wide = render_html(
        Table::make(&state)
            .column(TextColumn::make("id"))
            .column(TextColumn::make("name"))
            .column(TextColumn::make("team"))
            .column(TextColumn::make("note"))
            .column(TextColumn::make("amount"))
            .column(TextColumn::make("status")),
    );
    assert!(wide.contains("data-overflow=\"auto\""), "{wide}");
    assert!(wide.contains("x-data=\"kxedScrollShadow()\""), "{wide}");

    let opt_out = render_html(
        Table::make(&state)
            .column(TextColumn::make("id"))
            .column(TextColumn::make("name"))
            .column(TextColumn::make("team"))
            .column(TextColumn::make("note"))
            .column(TextColumn::make("amount"))
            .column(TextColumn::make("status"))
            .without_scroll_x(),
    );
    assert!(!opt_out.contains("data-overflow=\"auto\""), "{opt_out}");
}

#[tokio::test]
async fn multi_column_pinning_emits_data_pin_and_sticky_actions_by_default() {
    let state = make_state(None, TableCapabilities::new()).await;
    let html = render_html(
        Table::make(&state)
            .column(TextColumn::make("id").fixed_start())
            .column(TextColumn::make("name").fixed_start())
            .column(TextColumn::make("team"))
            .column(TextColumn::make("score").fixed_end())
            .selectable()
            .row_actions([Button::make("Edit").action("edit")]),
    );
    assert!(html.contains("data-pin=\"start\""), "{html}");
    assert!(html.contains("data-pin=\"end\""), "{html}");
    assert!(
        html.matches("data-pin=\"start\"").count() >= 6,
        "leading + 2 start-pinned cols across header and rows: {html}"
    );
    assert!(
        html.matches("data-pin=\"end\"").count() >= 4,
        "end-pinned col + sticky actions across header and rows: {html}"
    );

    let unpinned_actions = render_html(
        Table::make(&state)
            .column(TextColumn::make("name"))
            .row_actions([Button::make("Edit").action("edit")])
            .without_sticky_actions(),
    );
    assert!(
        !unpinned_actions.contains("data-pin=\"end\""),
        "{unpinned_actions}"
    );
}

#[tokio::test]
async fn runtime_pin_unpin_updates_state_url_and_column_panel() {
    let caps = TableCapabilities::new().columns(["id", "name", "team"]);
    let mut state = make_state(None, caps.clone()).await;

    let action = state.pin_column_action();
    assert_eq!(action, "$table.orders.pin_column");

    let outcome = state.apply_event(&call(&action, json!(["team", "start"])));
    assert_eq!(outcome, TableEvent::Unchanged);
    assert_eq!(
        state.query().pinned_column("team"),
        Some(Some(ColumnFixed::Start))
    );

    state.apply_event(&update(
        &state.pin_target(),
        json!({"$pin": "id", "side": "none"}),
    ));
    assert_eq!(state.query().pinned_column("id"), Some(None));

    // Undeclared column is rejected.
    state.apply_event(&call(&action, json!(["secret", "end"])));
    assert_eq!(state.query().pinned_column("secret"), None);

    let url = state.url_for(state.query());
    assert!(url.contains("orders_pin="), "{url}");

    let (_, query) = url.split_once('?').expect("query string");
    let reloaded = make_state(Some(query), caps).await;
    assert_eq!(
        reloaded.query().pinned_column("team"),
        Some(Some(ColumnFixed::Start))
    );
    assert_eq!(reloaded.query().pinned_column("id"), Some(None));

    let html = render_html(
        Table::make(&reloaded)
            .column(TextColumn::make("id").fixed_start())
            .column(TextColumn::make("name"))
            .column(TextColumn::make("team"))
            .pinnable_columns(),
    );
    assert!(
        html.contains("data-livecell-click=\"$table.orders.pin_column\""),
        "{html}"
    );
    assert!(html.contains("data-pin-action=\"start\""), "{html}");
    assert!(html.contains("data-pin-action=\"end\""), "{html}");
    assert!(html.contains("data-pin-action=\"none\""), "{html}");
    let pin_tag = |label: &str| {
        html.split('<')
            .find(|tag| tag.contains(&format!("aria-label=\"{label}\"")))
            .unwrap_or_else(|| panic!("{label}: {html}"))
    };
    let pinned = pin_tag("Pin left: Team");
    assert!(pinned.contains("aria-pressed=\"true\""), "{pinned}");
    assert!(pinned.contains("kxed-button-light"), "{pinned}");
    let other = pin_tag("Pin right: Team");
    assert!(other.contains("kxed-action-icon"), "{other}");
    assert!(other.contains("kxed-button-subtle"), "{other}");
    let unpin = pin_tag("Unpin: Team");
    assert!(!unpin.contains(" disabled"), "固定中的列可以取消：{unpin}");
    assert!(!unpin.contains("aria-pressed"), "{unpin}");
    let loose = pin_tag("Unpin: Name");
    assert!(
        loose.contains(" disabled"),
        "未固定的列没有可取消的：{loose}"
    );
    assert!(loose.contains("kxed-button-subtle"), "{loose}");

    let zh = crate::sdui::i18n::Locale::parse("zh-CN").expect("zh-CN");
    let ctx = Render::empty();
    let zh_html = Table::make(&reloaded)
        .column(TextColumn::make("team"))
        .pinnable_columns()
        .render_schema_to_string(&ctx.ctx().with_language(&zh, None));
    assert!(zh_html.contains("固定左侧"), "{zh_html}");
    assert!(zh_html.contains("固定右侧"), "{zh_html}");
    assert!(zh_html.contains("取消固定"), "{zh_html}");
}

#[tokio::test]
async fn multi_column_sort_url_events_headers_and_stable_memory_order() {
    let caps = TableCapabilities::new().sortable(["team", "score", "name"]);
    let mut state = make_state(None, caps.clone()).await;

    let sort_target = state.field_target("sort");
    assert_eq!(
        state.apply_event(&update(&sort_target, json!("team"))),
        TableEvent::Reload
    );
    assert_eq!(
        state.apply_event(&update(&sort_target, json!({"$multi": "score"}))),
        TableEvent::Reload
    );
    assert_eq!(
        state.apply_event(&update(&sort_target, json!({"$multi": "score"}))),
        TableEvent::Reload
    );
    assert_eq!(
        state.query().sorts(),
        &[TableSort::ascending("team"), TableSort::descending("score"),]
    );
    assert_eq!(state.query().sort_priority("team"), Some(1));
    assert_eq!(state.query().sort_priority("score"), Some(2));

    let url = state.url_for(state.query());
    assert!(
        url.contains("orders_sort=team%3Aasc%2Cscore%3Adesc"),
        "{url}"
    );

    let (_, query) = url.split_once('?').expect("query");
    let reloaded = make_state(Some(query), caps).await;
    let keys: Vec<&str> = reloaded.records().iter().map(|r| r.key()).collect();
    // Alpha first (score 30 rows 3,4 keep stable input order, then score 10 row 1), then Beta row 2.
    assert_eq!(keys, ["3", "4", "1", "2"]);

    let html = render_html(
        Table::make(&reloaded)
            .column(TextColumn::make("team").sortable())
            .column(NumberColumn::make("score").sortable())
            .column(TextColumn::make("name").sortable()),
    );
    assert!(
        html.contains("<span class=\"kxed-sort-index\" aria-hidden=\"true\">1</span>"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-sort-index\" aria-hidden=\"true\">2</span>"),
        "{html}"
    );
    assert!(html.contains("data-kxed-multi-sort-url="), "{html}");

    // Removing secondary sort returns to single-column sort and hides priority badge.
    let mut single = reloaded.clone();
    single.apply_event(&update(&sort_target, json!({"$multi": "score"})));
    assert_eq!(single.query().sorts(), &[TableSort::ascending("team")]);
    assert_eq!(
        single.query().sort_direction("team"),
        Some(SortDirection::Ascending)
    );
    let single_html = render_html(
        Table::make(&single)
            .column(TextColumn::make("team").sortable())
            .column(NumberColumn::make("score").sortable()),
    );
    assert!(!single_html.contains("kxed-sort-index"), "{single_html}");
}

#[tokio::test]
async fn selection_stats_footer_hook_renders_for_selectable_tables() {
    let state = make_state(None, TableCapabilities::new()).await;
    let selectable = render_html(
        Table::make(&state)
            .column(TextColumn::make("name"))
            .selectable(),
    );
    assert!(
        selectable.contains(
            "<div class=\"kxed-selection-stats\" aria-live=\"polite\" data-kxed-selection-stats=\"\"></div>"
        ),
        "{selectable}"
    );

    let plain = render_html(Table::make(&state).column(TextColumn::make("name")));
    assert!(!plain.contains("data-kxed-selection-stats"), "{plain}");
}
