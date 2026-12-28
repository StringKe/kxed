use crate::sdui::table::{MemoryRecords, Table, TableState, TextColumn};
use crate::sdui::{Button, ClosureCtx, RenderCtx, Schema, SchemaRender};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn frame_precomputes_header_and_row_labels_once_across_many_rows() {
    let rows: Vec<Value> = (1..=12)
        .map(|i| json!({ "id": i, "name": format!("Row {i}"), "code": format!("C{i}") }))
        .collect();
    let mut state = TableState::new("items", Arc::new(MemoryRecords::new(rows)));
    state.load().await;

    let name_header_calls = Arc::new(AtomicUsize::new(0));
    let code_header_calls = Arc::new(AtomicUsize::new(0));
    let select_label_calls = Arc::new(AtomicUsize::new(0));
    let expand_label_calls = Arc::new(AtomicUsize::new(0));
    let collapse_label_calls = Arc::new(AtomicUsize::new(0));
    let move_up_calls = Arc::new(AtomicUsize::new(0));
    let move_down_calls = Arc::new(AtomicUsize::new(0));

    let nh = name_header_calls.clone();
    let ch = code_header_calls.clone();
    let sl = select_label_calls.clone();
    let el = expand_label_calls.clone();
    let cl = collapse_label_calls.clone();
    let mu = move_up_calls.clone();
    let md = move_down_calls.clone();

    let table = Table::make(&state)
        .selectable()
        .select_row_label(move |_: &ClosureCtx<'_>| {
            sl.fetch_add(1, Ordering::SeqCst);
            "Select row".to_string()
        })
        .reorderable()
        .reorder_step_labels(
            move |_: &ClosureCtx<'_>| {
                mu.fetch_add(1, Ordering::SeqCst);
                "Up".to_string()
            },
            move |_: &ClosureCtx<'_>| {
                md.fetch_add(1, Ordering::SeqCst);
                "Down".to_string()
            },
        )
        .expandable(|_, sink| sink.buf.push_static("detail"))
        .expand_labels(
            move |_: &ClosureCtx<'_>| {
                el.fetch_add(1, Ordering::SeqCst);
                "Expand".to_string()
            },
            move |_: &ClosureCtx<'_>| {
                cl.fetch_add(1, Ordering::SeqCst);
                "Collapse".to_string()
            },
        )
        .stacked_on_narrow()
        .sticky_actions()
        .with_column_settings()
        .row_actions(Schema::new().component(Button::make("Edit")))
        .column(
            TextColumn::make("name")
                .label(move |_: &ClosureCtx<'_>| {
                    nh.fetch_add(1, Ordering::SeqCst);
                    "Name".to_string()
                })
                .fixed_start()
                .width("12rem"),
        )
        .column(
            TextColumn::make("code")
                .label(move |_: &ClosureCtx<'_>| {
                    ch.fetch_add(1, Ordering::SeqCst);
                    "Code".to_string()
                })
                .fixed_end()
                .width("8rem"),
        );

    let html = RenderCtx::new("p", 0).render_to_string(table);
    assert!(html.contains("data-label=\"Name\""));
    assert!(html.contains("data-label=\"Code\""));
    assert!(html.contains("data-stack-title=\"\""));
    assert!(html.contains("kxed-table-fixed-start-edge"));
    assert!(html.contains("kxed-table-fixed-end-edge"));

    // 表头一次，列设置面板一次；与行数无关。
    assert_eq!(name_header_calls.load(Ordering::SeqCst), 2);
    assert_eq!(code_header_calls.load(Ordering::SeqCst), 2);
    assert_eq!(select_label_calls.load(Ordering::SeqCst), 1);
    assert_eq!(expand_label_calls.load(Ordering::SeqCst), 1);
    assert_eq!(collapse_label_calls.load(Ordering::SeqCst), 1);
    assert_eq!(move_up_calls.load(Ordering::SeqCst), 1);
    assert_eq!(move_down_calls.load(Ordering::SeqCst), 1);
}

/// 操作列表头直接显示列名，与其他列表头一样可见。
#[tokio::test]
async fn row_actions_header_shows_its_label() {
    let mut state = TableState::new(
        "items",
        Arc::new(MemoryRecords::new(vec![json!({"id": 1})])),
    );
    state.load().await;
    let table = Table::make(&state)
        .row_actions_label("Ops")
        .row_actions(Schema::new().component(Button::make("Edit")))
        .column(TextColumn::make("id"));
    let html = crate::sdui::strip_kx_anchors(&RenderCtx::new("p", 0).render_to_string(table));
    assert!(html.contains(">Ops</th>"), "{html}");
    assert!(
        !html.contains("<span class=\"kxed-sr-only\">Ops</span>"),
        "{html}"
    );
}
