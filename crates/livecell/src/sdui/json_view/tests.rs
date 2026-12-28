//! JSON 查看器合同：路径写法、截断预算、转义与复用入口。

use super::{JsonColumn, JsonEntry, JsonSegment, JsonView, json_path_child, render_json};
use crate::sdui::{Infolist, MemoryRecords, RenderSsrExt, Table, TableState};
use serde_json::{Value, json};
use std::sync::Arc;

fn markup(value: &Value, view: &JsonView) -> String {
    let html = render_json(value, view).render_to_string();
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

#[test]
fn paths_use_dot_keys_bracket_indices_and_quoted_odd_keys() {
    assert_eq!(json_path_child("$", JsonSegment::Key("user")), "$.user");
    assert_eq!(
        json_path_child("$.user", JsonSegment::Index(2)),
        "$.user[2]"
    );
    assert_eq!(json_path_child("$", JsonSegment::Key("a b")), "$[\"a b\"]");
    assert_eq!(
        json_path_child("$", JsonSegment::Key("9lives")),
        "$[\"9lives\"]"
    );
    assert_eq!(json_path_child("$", JsonSegment::Key("")), "$[\"\"]");
}

#[test]
fn nodes_render_as_nested_disclosures_with_copyable_paths() {
    let html = crate::sdui::strip_kx_anchors(&markup(
        &json!({"user": {"tags": ["a", 1, true, null]}}),
        &JsonView::make(),
    ));

    assert!(html.contains("class=\"kxed-json\""));
    assert!(html.contains("role=\"group\""));
    assert!(html.contains("aria-label=\"JSON\""));
    assert!(html.contains("dir=\"ltr\""));
    let line_pos = html
        .find("<div class=\"kxed-json-line\">")
        .expect("json line");
    let copy_pos = html
        .find("<span class=\"kxed-json-copy\">")
        .expect("json copy");
    assert!(line_pos < copy_pos, "{html}");
    assert!(html.contains("<details open"));
    assert!(html.contains("data-livecell-copy=\"$.user.tags[0]\""));
    assert!(html.contains("aria-label=\"Copy path $.user.tags[3]\""));
    assert!(html.contains("<span class=\"kxed-json-string\">\"a\"</span>"));
    assert!(html.contains("<span class=\"kxed-json-number\">1</span>"));
    assert!(html.contains("<span class=\"kxed-json-boolean\">true</span>"));
    assert!(html.contains("<span class=\"kxed-json-null\">null</span>"));
    assert!(html.contains("Array(4)"));
    assert!(!html.contains("data-json-truncated"));
}

#[test]
fn containers_deeper_than_expand_depth_start_collapsed() {
    let html = markup(
        &json!({"a": {"b": {"c": 1}}}),
        &JsonView::make().expand_depth(1),
    );

    assert_eq!(html.matches("<details open").count(), 1);
    assert_eq!(html.matches("<details").count(), 3);
}

#[test]
fn wide_arrays_are_cut_at_max_items_and_report_the_rest() {
    let items: Vec<Value> = (0..30).map(Value::from).collect();
    let html = markup(&Value::Array(items), &JsonView::make().max_items(5));

    assert!(html.contains("data-livecell-copy=\"$[4]\""));
    assert!(!html.contains("data-livecell-copy=\"$[5]\""));
    assert!(html.contains("+25 more"));
    assert!(html.contains("data-json-truncated=\"true\""));
}

#[test]
fn the_node_budget_caps_the_whole_tree_across_levels() {
    let rows: Vec<Value> = (0..40)
        .map(|index| json!({"id": index, "name": "n"}))
        .collect();
    let html = markup(
        &Value::Array(rows),
        &JsonView::make().max_items(100).max_nodes(10),
    );

    assert!(
        html.matches("class=\"kxed-json-node\" data-json-path=")
            .count()
            <= 10
    );
    assert!(html.contains("data-json-truncated=\"true\""));
    assert!(html.contains(" more"));
}

#[test]
fn deep_values_stop_at_max_depth_and_long_strings_are_cut_by_char() {
    let deep = json!({"a": {"b": {"c": {"d": 1}}}});
    let html = markup(&deep, &JsonView::make().max_depth(2));
    assert!(!html.contains("data-livecell-copy=\"$.a.b.c.d\""));
    assert!(html.contains("data-json-truncated=\"true\""));

    let long = json!({"text": "汉".repeat(30)});
    let html = markup(&long, &JsonView::make().max_string(10));
    assert!(html.contains(&format!("\"{}...\"", "汉".repeat(10))));
    assert!(html.contains("(30 chars)"));
}

#[test]
fn keys_and_strings_are_escaped_as_text() {
    let html = markup(
        &json!({"<b>": "<script>alert(1)</script>"}),
        &JsonView::make(),
    );

    assert!(!html.contains("<script>"));
    assert!(!html.contains("<b>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("data-livecell-copy=\"$[&quot;&lt;b&gt;&quot;]\""));
}

#[test]
fn copy_buttons_can_be_turned_off() {
    let html = markup(&json!({"a": 1}), &JsonView::make().without_copy_paths());
    assert!(!html.contains("kxed-json-copy"));
}

#[test]
fn the_entry_reuses_the_viewer_and_falls_back_to_the_placeholder() {
    let html = crate::sdui::strip_kx_anchors(
        &Infolist::make(json!({"meta": {"k": "v"}, "empty": null}))
            .entry(JsonEntry::make("meta"))
            .entry(JsonEntry::make("empty").placeholder("none"))
            .render_to_string(),
    );

    assert!(html.contains("aria-label=\"Meta\""));
    assert!(html.contains("data-livecell-copy=\"$.k\""));
    assert!(html.contains(
        "<div class=\"kxed-infolist-code-box\"><span class=\"kxed-infolist-code-language\">JSON</span><div class=\"kxed-json\""
    ));
    // 整块复制键复制紧凑 JSON 原文；取值为空的条目只显示占位，不出复制键。
    assert!(
        html.contains(
            "aria-label=\"Copy: Meta\" data-livecell-copy=\"{&quot;k&quot;:&quot;v&quot;}\""
        ),
        "{html}"
    );
    let empty = &html[html.find(">Empty").expect("empty entry")..];
    assert!(!empty.contains("data-kxed-copy-button"), "{html}");
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">none</span>"));
}

#[tokio::test]
async fn the_table_column_renders_a_collapsed_tree_per_row() {
    let source = Arc::new(MemoryRecords::new(vec![
        json!({"id": 1, "payload": {"ok": true}}),
    ]));
    let mut state = TableState::new("events", source);
    state.load().await;
    let html = Table::make(&state)
        .column(JsonColumn::make("payload"))
        .render_to_string();

    assert!(html.contains("class=\"kxed-json\""));
    assert!(html.contains("data-livecell-copy=\"$.ok\""));
    assert!(!html.contains("<details open"));
}
