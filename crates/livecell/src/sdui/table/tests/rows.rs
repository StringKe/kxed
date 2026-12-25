//! 行级外观合同：新增行标记、行内控件的 compact 档与行动作容器。断言只看渲染出的 HTML。

use super::support::{Render, users};
use crate::sdui::table::{
    FilterOption, FiltersLayout, ImageColumn, SelectFilter, Table, TextColumn,
};
use crate::sdui::{Button, SchemaComponentExt};

fn row<'a>(html: &'a str, key: &str) -> &'a str {
    let start = html
        .find(&format!("data-livecell-key=\"row:{key}\""))
        .expect("row is rendered");
    let open = html[..start].rfind("<tr").expect("row tag");
    let end = html[start..].find("</tr>").expect("row end") + start;
    &html[open..end]
}

/// 跳转占位按这张表真实有的列、勾选、图片列与筛选器出形状，占位到内容之间不跳变。
#[tokio::test]
async fn the_list_skeleton_follows_the_columns_selection_and_filters_the_table_really_has() {
    let state = users(1).await;
    let table = || Table::make(&state).column(TextColumn::make("name"));
    let filter = |name: &str| SelectFilter::make(name).options([FilterOption::new("on", "On")]);
    let filtered = |layout| {
        ["a", "b", "c", "d"]
            .into_iter()
            .fold(table(), |table, name| table.filter(filter(name)))
            .filters_layout(layout)
    };
    for (table, shape) in [
        (
            table()
                .column(ImageColumn::make("avatar"))
                .selectable()
                .filter(filter("status")),
            "list/p0.2kmc",
        ),
        (table().searchable(), "list/n0.1fc"),
        (filtered(FiltersLayout::Bar).searchable(), "list/b4.1fc"),
        (
            filtered(FiltersLayout::Query)
                .visible_filter_count(3)
                .searchable(),
            "list/q3.1fec",
        ),
        (
            filtered(FiltersLayout::Query).visible_filter_count(4),
            "list/q4.1c",
        ),
    ] {
        assert_eq!(table.route_skeleton().token(), shape);
    }
}

#[tokio::test]
async fn only_the_rows_named_as_added_carry_the_highlight_marker() {
    let state = users(3).await;
    let context = Render::empty();
    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .added_rows(vec!["2".to_string(), "missing".to_string()])
        .render_schema_to_string(&context.ctx());
    assert!(
        row(&html, "2").starts_with("<tr class=\"kxed-table-row\" data-livecell-added=\"\""),
        "{html}"
    );
    assert!(!row(&html, "1").contains("data-livecell-added"));
    assert!(!row(&html, "3").contains("data-livecell-added"));
    assert_eq!(html.matches("data-livecell-added").count(), 1);

    let plain = Table::make(&state)
        .column(TextColumn::make("name"))
        .render_schema_to_string(&context.ctx());
    assert!(!plain.contains("data-livecell-added"));
}

#[tokio::test]
async fn sdui_inline_controls_use_the_compact_subtle_button() {
    let state = users(3).await;
    let context = Render::empty();
    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .reorderable()
        .row_actions([Button::make("Edit").action("edit")])
        .render_schema_to_string(&context.ctx());
    let first = row(&html, "1");
    assert_eq!(
        first.matches("kxed-table-inline-action").count(),
        2,
        "上移与下移两个按钮：{first}"
    );
    assert!(
        first
            .split('<')
            .filter(|tag| tag.contains("kxed-table-inline-action"))
            .all(|tag| tag.contains("data-kxed-size=\"compact-xs\"")),
        "上移与下移与行动作同取 compact-xs 档：{first}"
    );
    assert!(
        super::support::strip_kx_anchors(first).contains("<div class=\"kxed-table-row-actions\">"),
        "{first}"
    );
    assert!(first.contains("data-livecell-click=\"edit\""));
}
