//! 整行入口落在哪一列、声明冲突时的调试期报错，以及行内按钮按行区分的可访问名。

use super::support::{Render, strip_kx_anchors, update, users};
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::table::{Table, TextColumn, TextInputColumn};
use crate::sdui::{ClosureCtx, SchemaComponentExt};
use serde_json::{Value, json};
use std::sync::Arc;

async fn linked(build: impl FnOnce(Table) -> Table) -> String {
    let state = users(2).await;
    let table = Table::make(&state)
        .record_url(|ctx: &ClosureCtx<'_>| format!("/users/{}", ctx.get("id").unwrap()));
    strip_kx_anchors(&build(table).render_schema_to_string(&Render::empty().ctx()))
}

async fn load(rows: Vec<Value>, query: TableQuery) -> TableState {
    let mut state =
        TableState::new("files", Arc::new(MemoryRecords::new(rows))).with_defaults(query);
    state.read_location("/files", None);
    state.load().await;
    state
}

#[tokio::test]
async fn the_row_link_skips_leading_columns_that_cannot_carry_it() {
    type Declare = fn(Table) -> Table;
    let leading: [(&str, Declare); 4] = [
        ("editable", |table| {
            table.column(TextInputColumn::make("status"))
        }),
        ("cell action", |table| {
            table.column(TextColumn::make("status").action("inspect"))
        }),
        ("without_record_link", |table| {
            table.column(TextColumn::make("status").without_record_link())
        }),
        ("declared title", |table| {
            table.column(TextInputColumn::make("status").record_title())
        }),
    ];
    for (name, first) in leading {
        let html = linked(|table| first(table).column(TextColumn::make("name"))).await;
        assert_eq!(
            html.matches("data-kxed-row-link").count(),
            2,
            "{name}: {html}"
        );
        assert!(
            html.contains("href=\"/users/1\">row 1</a></th>"),
            "{name}: {html}"
        );
    }
}

#[tokio::test]
#[should_panic(expected = "表格 users 声明了整行入口（record_url 或 record_action），但没有一列")]
async fn a_row_entry_without_a_column_to_carry_it_panics_in_debug_builds() {
    linked(|table| table.column(TextInputColumn::make("name"))).await;
}

/// 列设置收起了能承载链接的列是用户的操作，不算声明错误。
#[tokio::test]
async fn hiding_the_carrying_column_is_not_a_declaration_error() {
    let html = linked(|table| {
        table
            .column(TextColumn::make("name").hidden_by_default())
            .column(TextInputColumn::make("status"))
    })
    .await;
    assert!(!html.contains("data-kxed-row-link"), "{html}");
}

#[tokio::test]
#[should_panic(expected = "表格 users 的主列 name 写了 .url()")]
async fn a_main_column_with_its_own_url_panics_in_debug_builds() {
    linked(|table| {
        table
            .column(TextColumn::make("name").url("/elsewhere"))
            .column(TextColumn::make("status"))
    })
    .await;
}

#[tokio::test]
async fn another_column_may_link_elsewhere_beside_the_row_entry() {
    let html = linked(|table| {
        table
            .column(TextColumn::make("status").url("/elsewhere"))
            .column(TextColumn::make("name").record_title())
    })
    .await;
    assert_eq!(html.matches("data-kxed-row-link").count(), 2, "{html}");
    assert_eq!(html.matches("href=\"/elsewhere\"").count(), 2, "{html}");
}

#[tokio::test]
async fn reorder_and_expand_buttons_name_their_row() {
    let state = load(
        vec![
            json!({"id": 1, "name": "Ada"}),
            json!({"id": 2, "name": ""}),
        ],
        TableQuery::new(),
    )
    .await;
    let html = strip_kx_anchors(
        &Table::make(&state)
            .column(TextColumn::make("name"))
            .reorderable()
            .expandable(|_, sink| sink.buf.push_static("detail"))
            .render_schema_to_string(&Render::empty().ctx()),
    );
    // 第二行没有名称，用行主键而不是占位符。
    for name in [
        "Move up: Ada",
        "Move down: Ada",
        "Expand row: Ada",
        "Move up: 2",
        "Move down: 2",
        "Expand row: 2",
    ] {
        assert_eq!(
            html.matches(&format!("aria-label=\"{name}\"")).count(),
            1,
            "{name}: {html}"
        );
    }
    // 点下后念出的新位置：第一行下移到 2，第二行上移到 1；走不通的方向不带。
    for position in [1, 2] {
        let mark = format!("data-livecell-moved=\"{position}\"");
        assert_eq!(html.matches(&mark).count(), 1, "{mark}: {html}");
    }
}

#[tokio::test]
async fn a_custom_step_label_keeps_its_words_in_the_accessible_name() {
    let state = load(vec![json!({"id": 1, "name": "Ada"})], TableQuery::new()).await;
    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .reorderable()
        .reorder_step_labels("Earlier", "Later")
        .render_schema_to_string(&Render::empty().ctx());
    assert!(html.contains("aria-label=\"Earlier: Ada\""), "{html}");
    assert!(html.contains("aria-label=\"Later: Ada\""), "{html}");
}

#[tokio::test]
async fn tree_toggles_name_their_row() {
    let mut state = load(
        vec![
            json!({"id": 1, "name": "root 1", "parent_id": null}),
            json!({"id": 2, "name": "root 2", "parent_id": null}),
            json!({"id": 11, "name": "child 11", "parent_id": 1}),
            json!({"id": 21, "name": "child 21", "parent_id": 2}),
        ],
        TableQuery::new().with_tree("parent_id"),
    )
    .await;
    let target = state.expanded_target();
    state
        .handle_event(&update(&target, json!({"$toggle": "1"})))
        .await;
    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .render_schema_to_string(&Render::empty().ctx());
    assert!(
        html.contains("aria-label=\"Collapse row: root 1\""),
        "{html}"
    );
    assert!(html.contains("aria-label=\"Expand row: root 2\""), "{html}");
}
