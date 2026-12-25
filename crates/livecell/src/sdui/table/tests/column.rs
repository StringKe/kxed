use super::support::{Render, update, users};
use crate::sdui::table::column::cell_text;
use crate::sdui::table::records::{MemoryRecords, Record};
use crate::sdui::table::state::TableState;
use crate::sdui::table::{
    CheckboxColumn, ColorColumn, Column, ColumnOption, DateColumn, IconColumn, ImageColumn,
    NumberColumn, PreparedColumn, SelectColumn, Table, TableColumn, TableEvent, TextColumn,
    TextInputColumn, ToggleColumn,
};
use crate::sdui::{ClosureCtx, ElementKind, PreEscaped, RenderSink, SchemaComponentExt};
use serde_json::json;
use std::sync::Arc;

async fn render(table: impl FnOnce(Table) -> Table) -> String {
    let state = users(2).await;
    let context = Render::empty();
    super::support::strip_kx_anchors(
        &table(Table::make(&state)).render_schema_to_string(&context.ctx()),
    )
}

#[tokio::test]
async fn text_cells_escape_record_content_and_fall_back_to_a_placeholder() {
    let rows = vec![json!({"id": 1, "note": "<script>alert(1)</script>", "empty": null})];
    let mut state = TableState::new("notes", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(TextColumn::make("note"))
            .column(TextColumn::make("empty").placeholder("--"))
            .column(TextColumn::make("note").limit(6).badge())
            .render_schema_to_string(&context.ctx()),
    );

    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains(">--<"));
    assert!(html.contains(
        "<span data-kxed-tooltip-text=\"&lt;script&gt;alert(1)&lt;/script&gt;\" class=\"kxed-badge\" data-variant=\"light\">&lt;scrip...</span>"
    ));
}

/// 数据格式：数值右对齐带千分位，金额是「货币符号 + 数字」，日期时间是 `YYYY-MM-DD HH:mm:ss`，空值显示 `-`。
#[tokio::test]
async fn numbers_dates_and_empty_values_follow_the_data_format_rules() {
    let rows = vec![
        json!({"id": 1, "amount": 1234.5, "count": "12000", "at": "2026-09-05T11:22:33.120+08:00", "note": null}),
        json!({"id": 2, "amount": -3, "count": "n/a", "at": "2026-09-05T11:22:33Z"}),
    ];
    let mut state = TableState::new("ledger", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(NumberColumn::make("amount").currency("¥"))
            .column(NumberColumn::make("count"))
            .column(DateColumn::make("at").utc())
            .column(TextColumn::make("note"))
            .render_schema_to_string(&Render::empty().ctx()),
    );

    let number =
        "class=\"kxed-table-cell kxed-table-number\" data-align=\"end\" style=\"text-align:end\">";
    assert!(html.contains(&format!("{number}¥1,234.50</td>")), "{html}");
    assert!(html.contains(&format!("{number}-¥3.00</td>")), "{html}");
    assert!(html.contains(&format!("{number}12,000</td>")), "{html}");
    assert!(html.contains(&format!("{number}n/a</td>")), "{html}");
    let header = html
        .split("<th")
        .find(|th| th.contains(">Amount</th>"))
        .expect("amount header");
    assert!(header.contains("text-align:end"), "{header}");
    assert!(header.contains("data-align=\"end\""), "{header}");
    assert!(html.contains(
        "<time datetime=\"2026-09-05T11:22:33.120+08:00\">2026-09-05 11:22:33 +08:00</time>"
    ));
    assert!(html.contains(">2026-09-05 11:22:33 UTC</time>"), "{html}");
    assert_eq!(
        html.matches("<span class=\"kxed-cell-empty\">—</span></td>")
            .count(),
        2,
        "{html}"
    );
}

/// 多币种订单：列表与详情用同一个按行取币种的闭包，前缀随记录变化。
#[tokio::test]
async fn number_columns_take_the_currency_from_each_row_like_number_entries() {
    let rows = vec![
        json!({"id": 1, "amount": 12, "currency": "USD "}),
        json!({"id": 2, "amount": 7.5, "currency": "EUR "}),
    ];
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let currency = |ctx: &ClosureCtx| cell_text(ctx.get("currency"));
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(NumberColumn::make("amount").currency(currency))
            .render_schema_to_string(&Render::empty().ctx()),
    );
    assert!(html.contains(">USD 12.00</td>"), "{html}");
    assert!(html.contains(">EUR 7.50</td>"), "{html}");
}

/// `viewer_locale` 按页面语言格式化：币种代码换成该语言的货币写法，非代码的符号拼在本地化数字前。
#[tokio::test]
async fn viewer_locale_number_columns_format_amounts_in_the_page_language() {
    let rows = vec![json!({"id": 1, "amount": 1234.5, "count": 12000})];
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let zh = crate::sdui::i18n::Locale::parse("zh-CN").unwrap();
    for (locale, usd) in [
        (crate::sdui::i18n::Locale::en(), "$1,234.50"),
        (zh, "US$1,234.50"),
    ] {
        let context = Render::empty();
        let html = super::support::strip_kx_anchors(
            &Table::make(&state)
                .column(NumberColumn::make("amount").currency("USD").viewer_locale())
                .column(NumberColumn::make("amount").currency("¥").viewer_locale())
                .column(NumberColumn::make("count").precision(1).viewer_locale())
                .render_schema_to_string(&context.ctx().with_language(&locale, None)),
        );
        assert!(html.contains(&format!(">{usd}</td>")), "{html}");
        assert!(html.contains(">¥1,234.50</td>"), "{html}");
        assert!(html.contains(">12,000.0</td>"), "{html}");
    }
}

#[tokio::test]
async fn cells_link_only_to_addresses_that_pass_the_scheme_allowlist() {
    let safe =
        render(|table| table.column(TextColumn::make("name").url(|_: &ClosureCtx| "/users/1")))
            .await;
    assert!(safe.contains("<a class=\"kxed-link\" data-livecell-navigate=\"\" href=\"/users/1\""));

    let blocked = render(|table| {
        table.column(TextColumn::make("name").url(|_: &ClosureCtx| "javascript:alert(1)"))
    })
    .await;
    assert!(!blocked.contains("javascript:"));
    assert!(!blocked.contains("kxed-link"));
}

#[tokio::test]
async fn a_column_link_declares_the_skeleton_of_its_target_page() {
    let html = render(|table| {
        table.column(
            TextColumn::make("name")
                .url(|_: &ClosureCtx| "/users/1")
                .skeleton(crate::sdui::RouteSkeleton::Detail),
        )
    })
    .await;
    assert!(
        html.contains(
            "<a class=\"kxed-link\" data-kxed-skeleton=\"detail\" data-livecell-navigate=\"\" href=\"/users/1\""
        ),
        "{html}"
    );
}

#[tokio::test]
async fn icon_image_and_color_cells_never_trust_the_record() {
    let rows = vec![
        json!({"id": 1, "state": "open", "low": true, "logo": "javascript:alert(1)", "brand": "red;position:fixed"}),
    ];
    let mut state = TableState::new("brands", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(IconColumn::make("state").icon("open", PreEscaped("O".to_string())))
            .column(
                IconColumn::make("low")
                    .label("Low stock")
                    .boolean(PreEscaped("!".to_string()), PreEscaped(String::new())),
            )
            .column(ImageColumn::make("logo").placeholder("no logo"))
            .column(ColorColumn::make("brand"))
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains("role=\"img\"") && html.contains(">O</span>"));
    assert!(html.contains("aria-label=\"State: open\""), "{html}");
    assert!(html.contains("aria-label=\"Low stock: Yes\""), "{html}");
    assert!(!html.contains("javascript:") && !html.contains("<img"));
    assert!(html.contains(">no logo<"));
    assert!(!html.contains("style="), "非法颜色不进 inline style");
    assert!(html.contains(">red;position:fixed<"));
}

#[tokio::test]
async fn an_icon_label_replaces_the_boolean_default_and_reads_the_row() {
    let rows = vec![json!({"id": 1, "low": true, "reason": "stock 4, threshold 20"})];
    let mut state = TableState::new("brands", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let context = Render::empty();
    let html = Table::make(&state)
        .column(
            IconColumn::make("low")
                .label("Low stock")
                .boolean(PreEscaped("!".to_string()), PreEscaped(String::new()))
                .icon_label("true", |ctx: &ClosureCtx<'_>| cell_text(ctx.get("reason"))),
        )
        .render_schema_to_string(&context.ctx());

    assert!(
        html.contains("aria-label=\"Low stock: stock 4, threshold 20\""),
        "{html}"
    );
    assert!(html.contains("title=\"stock 4, threshold 20\""), "{html}");
    assert!(!html.contains(": Yes"), "{html}");
}

#[tokio::test]
async fn editable_cells_bind_into_the_table_edit_namespace() {
    let html = render(|table| {
        table
            .column(SelectColumn::make("status").options([ColumnOption::new("open", "Open")]))
            .column(ToggleColumn::make("active"))
            .column(CheckboxColumn::make("done"))
            .column(TextInputColumn::make("name"))
    })
    .await;

    assert!(!html.contains("<select"), "{html}");
    assert!(html.contains("role=\"combobox\""), "{html}");
    assert!(html.contains("data-livecell-model=\"field:$table.users.$edit.status:1\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.$edit.active:1\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.$edit.done:1\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.$edit.name:2\""));
    assert!(html.contains("role=\"switch\""));
    assert!(html.contains("value=\"row 1\""));
    assert!(
        html.contains("aria-selected=\"true\" data-kxed-label=\"Open\" data-kxed-value=\"open\"")
    );
}

#[tokio::test]
async fn edit_paths_survive_dots_and_never_grow_an_array() {
    let state = users(2).await;
    let target = state.edit_target("team.name", "42.x");
    assert_eq!(target, "field:$table.users.$edit.team%2Ename:42%2Ex");

    let event = update(&target, json!("core"));
    let edit = state
        .parse_edit(&event)
        .expect("edit target belongs to this table");
    assert_eq!(edit.column, "team.name");
    assert_eq!(edit.key, "42.x");
    assert_eq!(edit.value, json!("core"));

    let mut state = state;
    assert_eq!(state.apply_event(&event), TableEvent::Ignored);
    assert!(
        state
            .parse_edit(&update("field:$table.orders.$edit.qty:1", json!(2)))
            .is_none()
    );

    let mut store = json!({});
    let numeric = update(&state.edit_target("qty", "300"), json!(7));
    assert_eq!(
        crate::sdui::store::apply_field_operation(&mut store, &numeric),
        crate::sdui::store::FieldApply::Written
    );
    assert_eq!(
        store,
        json!({"$table": {"users": {"$edit": {"qty:300": 7}}}})
    );
}

#[tokio::test]
async fn table_edit_accepts_only_declared_enabled_columns_on_the_current_page() {
    let state = users(2).await;
    let context = Render::empty();
    let table = Table::make(&state)
        .column(TextColumn::make("name"))
        .column(SelectColumn::make("status").options([ColumnOption::new("open", "Open")]))
        .column(
            ToggleColumn::make("active")
                .disabled_if(|ctx: &ClosureCtx| ctx.get("id") == Some(&json!(2))),
        );
    let edit = |column: &str, key: &str, value: serde_json::Value| {
        table.edit(
            &context.ctx(),
            &update(&state.edit_target(column, key), value),
        )
    };

    assert!(edit("status", "1", json!("open")).is_some());
    assert!(edit("active", "1", json!(true)).is_some());
    assert!(edit("name", "1", json!("admin")).is_none(), "只读列");
    assert!(
        edit("status", "1", json!("admin")).is_none(),
        "选项之外的值"
    );
    assert!(edit("active", "2", json!(true)).is_none(), "disabled 行");
    assert!(
        edit("status", "7", json!("open")).is_none(),
        "当前页之外的行"
    );
}

#[tokio::test]
async fn table_edit_rejects_an_editable_column_hidden_from_this_viewer() {
    let state = users(2).await;
    let context = Render::empty();
    let table = Table::make(&state)
        .column(ToggleColumn::make("approved").visible(false))
        .column(ToggleColumn::make("active"));
    let html = table.render_schema_to_string(&context.ctx());
    assert!(!html.contains("$edit.approved"), "{html}");

    let edit = |column: &str| {
        table.edit(
            &context.ctx(),
            &update(&state.edit_target(column, "1"), json!(true)),
        )
    };
    assert!(edit("approved").is_none(), "不可见列不接受伪造编辑");
    assert!(edit("active").is_some());
}

#[test]
fn record_values_become_one_line_of_escaped_text() {
    assert_eq!(cell_text(None), "");
    assert_eq!(cell_text(Some(&json!(null))), "");
    assert_eq!(cell_text(Some(&json!(true))), "true");
    assert_eq!(cell_text(Some(&json!(12.5))), "12.5");
    assert_eq!(cell_text(Some(&json!("Ada"))), "Ada");
    assert_eq!(cell_text(Some(&json!(["a", 2, null]))), "a, 2");
    assert_eq!(cell_text(Some(&json!({"a": 1}))), "{\"a\":1}");
}

/// 第三方列只实现 `TableColumn`，就与内置列混排。
struct KeyColumn(Column);

impl TableColumn for KeyColumn {
    fn column(&self) -> &Column {
        &self.0
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("#");
        sink.buf.push_escaped(cell.key());
    }
}

#[tokio::test]
async fn a_third_party_column_declares_its_own_theme_slot() {
    const SLOT: ElementKind = ElementKind::new("app-key-cell");
    let html = render(|t| {
        t.column(KeyColumn(Column::new("id", SLOT)))
            .column(TextColumn::make("name"))
    })
    .await;
    assert!(html.contains("<td class=\"app-key-cell\">#1</td>") && html.contains(">Name</th>"));
    assert_eq!(Record::keyed(json!({"id": 9}), "id", 0).key(), "9");
}
