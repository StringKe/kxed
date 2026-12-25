use super::support::{Render, users};
use crate::sdui::SchemaComponentExt;
use crate::sdui::table::{Table, TextColumn};

async fn render(build: impl FnOnce(Table) -> Table) -> String {
    let state = users(2).await;
    let context = Render::empty();
    super::support::strip_kx_anchors(
        &build(Table::make(&state)).render_schema_to_string(&context.ctx()),
    )
}

/// 顶栏里文案为 `label` 的按钮的开标签。
fn button<'a>(html: &'a str, label: &str) -> &'a str {
    let end = html
        .find(&format!(">{label}<"))
        .unwrap_or_else(|| panic!("{label}: {html}"));
    let start = html[..end].rfind("<button").expect("button tag");
    &html[start..end]
}

#[tokio::test]
async fn select_all_writes_every_column_at_once_and_reset_greys_out_at_the_declared_default() {
    let html = render(|table| {
        table
            .column(TextColumn::make("name"))
            .column(TextColumn::make("email"))
            .column(TextColumn::make("status").hidden_by_default())
    })
    .await;

    assert!(html.contains("<strong>2</strong>"), "{html}");
    assert!(html.contains("/ 3 columns shown"), "{html}");
    let select_all = button(&html, "Select all");
    assert!(!select_all.contains("disabled"), "{select_all}");
    assert!(
        select_all.contains("data-livecell-update=\"field:$table.users.cols\""),
        "{select_all}"
    );
    assert!(
        select_all.contains(
            "data-livecell-update-value=\"[&quot;name&quot;,&quot;email&quot;,&quot;status&quot;]\""
        ),
        "{select_all}"
    );
    let reset = button(&html, "Reset");
    assert!(reset.contains("disabled"), "已经等于默认列：{reset}");
    assert!(!reset.contains("data-livecell-update"), "{reset}");
    assert!(
        !html.contains("disabled data-livecell-debounce"),
        "两列可见时都能取消"
    );
}

#[tokio::test]
async fn select_all_greys_out_when_every_column_shows_and_the_last_visible_column_is_locked() {
    let all = render(|table| {
        table
            .column(TextColumn::make("name"))
            .column(TextColumn::make("email"))
    })
    .await;
    assert!(button(&all, "Select all").contains("disabled"), "{all}");

    let one = render(|table| {
        table
            .column(TextColumn::make("name"))
            .column(TextColumn::make("status").hidden_by_default())
    })
    .await;
    assert!(
        one.contains("checked disabled data-livecell-debounce=\"0\" data-livecell-events=\"change\" data-livecell-model=\"field:$table.users.cols\" data-livecell-value=\"array\" type=\"checkbox\" value=\"name\""),
        "{one}"
    );

    let kept = render(|table| {
        table
            .column(TextColumn::make("name"))
            .column(TextColumn::make("code").always_visible())
    })
    .await;
    assert!(
        !kept.contains("disabled data-livecell-debounce"),
        "始终可见的列也算一列：{kept}"
    );
}
