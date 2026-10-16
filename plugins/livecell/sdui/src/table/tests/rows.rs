//! 行级外观合同：新增行标记、行内控件的 compact 档与行动作容器。断言只看渲染出的 HTML。

use super::support::{users, Render};
use crate::table::{Table, TextColumn};
use crate::{Button, SchemaComponent};

fn row<'a>(html: &'a str, key: &str) -> &'a str {
    let start = html
        .find(&format!("data-livecell-key=\"row:{key}\""))
        .expect("row is rendered");
    let open = html[..start].rfind("<tr").expect("row tag");
    let end = html[start..].find("</tr>").expect("row end") + start;
    &html[open..end]
}

#[tokio::test]
async fn only_the_rows_named_as_added_carry_the_highlight_marker() {
    let state = users(3).await;
    let context = Render::empty();
    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .added_rows(vec!["2".to_string(), "missing".to_string()])
        .render_schema(&context.ctx())
        .into_string();
    assert!(
        row(&html, "2").starts_with("<tr class=\"kxed-table-row\" data-livecell-added=\"\""),
        "{html}"
    );
    assert!(!row(&html, "1").contains("data-livecell-added"));
    assert!(!row(&html, "3").contains("data-livecell-added"));
    assert_eq!(html.matches("data-livecell-added").count(), 1);

    let plain = Table::make(&state)
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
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
        .render_schema(&context.ctx())
        .into_string();
    let first = row(&html, "1");
    assert_eq!(
        first.matches("kxed-table-inline-action").count(),
        2,
        "上移与下移两个按钮：{first}"
    );
    assert!(
        !first.contains("data-kxed-size"),
        "行内控件不走 Size 档位，高度来自 compact：{first}"
    );
    assert!(
        first.contains("<div class=\"kxed-table-row-actions\">"),
        "{first}"
    );
    assert!(first.contains("data-livecell-click=\"edit\""));
}
