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
    assert!(reset.contains("data-kxed-columns-reset"), "{reset}");
    assert!(
        !select_all.contains("data-kxed-columns-reset"),
        "{select_all}"
    );
    assert!(
        !html.contains("disabled data-livecell-debounce"),
        "两列可见时都能取消"
    );
}

#[tokio::test]
async fn select_all_greys_out_when_every_column_shows_and_the_last_visible_column_is_locked() {
    let all = render(|table| {
        table
            .with_column_settings()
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
            .with_column_settings()
            .column(TextColumn::make("name"))
            .column(TextColumn::make("code").always_visible())
    })
    .await;
    assert!(
        !kept.contains("disabled data-livecell-debounce"),
        "始终可见的列也算一列：{kept}"
    );
}

/// 缺省只在用得上时放列设置：全部列默认显示（含超过 8 列的宽表）时不渲染，搜索框也不算理由。
#[tokio::test]
async fn column_settings_show_by_default_only_when_they_are_useful() {
    const PANEL: &str = "field:$table.users.cols";
    let with_columns = |count: usize| {
        move |table: Table| {
            (0..count).fold(table.searchable(), |table, index| {
                table.column(TextColumn::make(format!("c{index}")))
            })
        }
    };

    assert!(!render(with_columns(8)).await.contains(PANEL));
    assert!(!render(with_columns(9)).await.contains(PANEL));
    assert!(
        render(|table| {
            with_columns(2)(table).column(TextColumn::make("status").hidden_by_default())
        })
        .await
        .contains(PANEL)
    );
    assert!(
        !render(|table| {
            table.column(TextColumn::make("name")).column(
                TextColumn::make("status")
                    .hidden_by_default()
                    .always_visible(),
            )
        })
        .await
        .contains(PANEL)
    );
    assert!(
        render(|table| with_columns(2)(table).reorderable_columns())
            .await
            .contains(PANEL)
    );
    assert!(
        render(|table| with_columns(2)(table).pinnable_columns())
            .await
            .contains(PANEL)
    );
    assert!(
        render(|table| with_columns(2)(table).with_column_settings())
            .await
            .contains(PANEL)
    );
}

/// 全部列默认显示且无搜索/筛选/其他工具条控件时，列设置隐藏且整条工具栏不渲染，不占空行。
#[tokio::test]
async fn all_visible_columns_without_other_toolbar_controls_omits_toolbar_row() {
    let html = render(|table| {
        (0..10).fold(table, |table, index| {
            table.column(TextColumn::make(format!("c{index}")))
        })
    })
    .await;

    assert!(!html.contains("field:$table.users.cols"), "{html}");
    assert!(!html.contains("kxed-table-toolbar"), "{html}");
}

/// 手动显式控制严格覆盖自动逻辑：强制开启在全列默认显示时仍渲染，强制关闭在存在默认隐藏列或列管理能力时仍不渲染。
#[tokio::test]
async fn explicit_column_settings_override_auto_visibility() {
    const PANEL: &str = "field:$table.users.cols";

    let forced_on = render(|table| {
        table
            .with_column_settings()
            .column(TextColumn::make("name"))
            .column(TextColumn::make("email"))
    })
    .await;
    assert!(forced_on.contains(PANEL), "{forced_on}");
    assert!(forced_on.contains("kxed-table-toolbar"), "{forced_on}");

    let forced_off = render(|table| {
        table
            .without_column_settings()
            .reorderable_columns()
            .pinnable_columns()
            .column(TextColumn::make("name"))
            .column(TextColumn::make("status").hidden_by_default())
    })
    .await;
    assert!(!forced_off.contains(PANEL), "{forced_off}");
    assert!(!forced_off.contains("kxed-table-toolbar"), "{forced_off}");
}

/// 旧链接收起了列时面板要在，否则那一列找不回来。
#[tokio::test]
async fn a_link_that_hides_columns_brings_the_panel_back() {
    let mut state = users(2).await;
    let context = Render::empty();
    let html = |state: &crate::sdui::table::TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .column(TextColumn::make("email"))
            .render_schema_to_string(&context.ctx())
    };
    assert!(!html(&state).contains("field:$table.users.cols"));
    state.read_location("/users", Some("users_cols=name"));
    assert!(html(&state).contains("field:$table.users.cols"));
}
