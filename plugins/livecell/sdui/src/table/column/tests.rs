use super::{
    cell_text, BadgeColumn, DateColumn, PreparedColumn, ProgressColumn, RatingColumn, TableColumn,
    TextColumn,
};
use crate::table::query::TableQuery;
use crate::table::records::{MemoryRecords, Record};
use crate::table::state::TableState;
use crate::table::Table;
use crate::{ClosureCtx, Color, Html, HtmlTd, HtmlTh, SchemaComponent, ToHtml};
use serde_json::{json, Value};
use std::sync::Arc;

/// 与 `table::render` 里的单元格组装同形：`<td>` 属性来自 chrome，内容来自列自己，悬停说明包在内容外。
/// 装饰同时落在几处，只看内容会漏掉说明与语义色。
fn render(column: &dyn TableColumn, value: Value) -> Html {
    let record = Record::new("1", value);
    let base = ClosureCtx::empty();
    let ctx = base.for_record(record.value());
    let chrome = column.column();
    let prepared = PreparedColumn::new(chrome, ctx, &record, "$table.demo");
    let body = chrome.with_cell_tooltip(&ctx, column.cell(&prepared));
    HtmlTd::new()
        .with_attributes(chrome.cell_attributes(&ctx))
        .child(body)
        .to_html()
        .with_assets(&chrome.assets)
}

fn cell(column: &dyn TableColumn, value: Value) -> String {
    let html = render(column, value).into_string();
    crate::csp_subset::assert_csp_subset(&html);
    html
}

#[test]
fn character_truncation_keeps_code_points_whole_and_publishes_the_full_text() {
    let html = cell(
        &TextColumn::make("note").limit(4),
        json!({"note": "中文字符串测试"}),
    );

    assert!(html.contains(">中文字符...</span>"), "{html}");
    assert!(html.contains("role=\"tooltip\""), "{html}");
    assert!(html.contains(">中文字符串测试</span>"), "{html}");
    assert!(!html.contains(" title="), "{html}");
}

#[test]
fn word_truncation_runs_before_the_affixes_so_they_are_never_cut() {
    let html = cell(
        &TextColumn::make("bio").words(2).prefix("[").suffix("]"),
        json!({"bio": "alpha beta gamma delta"}),
    );

    assert!(html.contains(">[alpha beta...]</span>"), "{html}");
    assert!(html.contains(">alpha beta gamma delta</span>"), "{html}");
}

#[test]
fn an_untruncated_value_gets_no_tooltip_and_an_explicit_tooltip_wins() {
    let short = cell(&TextColumn::make("note").limit(40), json!({"note": "ok"}));
    assert!(!short.contains("role=\"tooltip\""), "{short}");
    assert!(short.contains(">ok</td>"), "{short}");

    let tooltip = cell(
        &TextColumn::make("note").limit(2).tooltip("说明"),
        json!({"note": "overflowing"}),
    );
    assert!(tooltip.contains(">说明</span>"), "{tooltip}");
    assert!(!tooltip.contains(">overflowing</span>"), "{tooltip}");
    assert!(!tooltip.contains(" title="), "{tooltip}");
}

#[test]
fn the_copy_button_carries_the_record_value_not_the_decorated_text() {
    let html = cell(
        &TextColumn::make("token")
            .copyable()
            .copy_label("复制")
            .prefix("#"),
        json!({"token": "abc"}),
    );

    assert!(html.contains(">#abc"), "{html}");
    assert!(html.contains("data-livecell-copy=\"abc\""), "{html}");
    assert!(html.contains("class=\"kxed-copy-button\""), "{html}");

    let empty = cell(
        &TextColumn::make("token").copyable(),
        json!({"token": null}),
    );
    assert!(!empty.contains("data-livecell-copy"), "{empty}");
}

#[test]
fn typography_and_semantic_colour_land_on_the_cell_element() {
    let html = cell(
        &TextColumn::make("name")
            .color(Color::Danger)
            .weight(crate::infolist::EntryWeight::Bold),
        json!({"name": "Ada"}),
    );

    assert!(
        html.contains("class=\"kxed-table-cell kxed-color-danger\""),
        "{html}"
    );
    assert!(html.contains("font-weight:700"), "{html}");
    assert!(html.contains("color:var(--kxed-danger-text)"), "{html}");
}

#[test]
fn badge_cells_map_values_to_semantic_colours_and_escape_the_record() {
    let column = BadgeColumn::make("status")
        .color_for("open", Color::Success)
        .colors([("closed", Color::Danger)]);

    let open = cell(&column, json!({"status": "open"}));
    assert!(
        open.contains(
            "<span class=\"kxed-badge kxed-color-success\" data-variant=\"light\">open</span>"
        ),
        "{open}"
    );
    assert!(
        !open.contains("data-kxed-size"),
        "表格徽章取 md 档，不写尺寸属性：{open}"
    );

    let unmapped = cell(&column, json!({"status": "<script>x</script>"}));
    assert!(
        unmapped.contains("<span class=\"kxed-badge\" data-variant=\"light\">&lt;script&gt;"),
        "{unmapped}"
    );
    assert!(!unmapped.contains("<script>"), "{unmapped}");
}

#[test]
fn an_empty_badge_value_falls_back_to_the_placeholder_without_a_pill() {
    let html = cell(
        &BadgeColumn::make("status").placeholder("--"),
        json!({"status": null}),
    );

    assert!(html.contains(">--</td>"), "{html}");
    assert!(!html.contains("kxed-badge"), "{html}");
}

#[test]
fn progress_cells_clamp_the_ratio_and_publish_aria_values() {
    let column = ProgressColumn::make("done").maximum(50.0).show_value();
    let html = cell(&column, json!({"done": 75}));

    assert!(html.contains("role=\"progressbar\""), "{html}");
    assert!(html.contains("aria-valuenow=\"75\""), "{html}");
    assert!(html.contains("aria-valuemax=\"50\""), "{html}");
    assert!(html.contains("aria-valuemin=\"0\""), "{html}");
    assert!(html.contains("style=\"--kxed-progress:100%\""), "{html}");
    assert!(html.contains("class=\"kxed-table-progress-bar\""), "{html}");
}

#[test]
fn a_non_numeric_progress_value_degrades_to_text() {
    let html = cell(
        &ProgressColumn::make("done").placeholder("n/a"),
        json!({"done": "soon"}),
    );

    assert!(html.contains(">soon</td>"), "{html}");
    assert!(!html.contains("progressbar"), "{html}");
}

#[test]
fn rating_cells_light_up_rounded_stars_and_name_the_score() {
    let html = cell(&RatingColumn::make("score"), json!({"score": 3.4}));

    assert!(html.contains("aria-label=\"3.4 / 5\""), "{html}");
    assert_eq!(html.matches("kxed-table-rating-star").count(), 5, "{html}");
    assert_eq!(html.matches("data-filled").count(), 3, "{html}");
}

#[test]
fn a_rating_above_the_maximum_never_lights_more_stars_than_declared() {
    let html = cell(&RatingColumn::make("score").stars(3), json!({"score": 9}));

    assert_eq!(html.matches("kxed-table-rating-star").count(), 3, "{html}");
    assert_eq!(html.matches("data-filled").count(), 3, "{html}");
}

#[test]
fn date_cells_keep_the_machine_value_and_delegate_the_human_text() {
    let iso = cell(
        &DateColumn::make("created_at").date_only(),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(
        iso.contains("<time datetime=\"2026-09-05T11:22:33Z\">2026-09-05</time>"),
        "{iso}"
    );

    let formatted = cell(
        &DateColumn::make("created_at").format_state_using(|_: &ClosureCtx| "五日前"),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(formatted.contains(">五日前</time>"), "{formatted}");

    let missing = cell(
        &DateColumn::make("created_at").placeholder("--"),
        json!({"created_at": null}),
    );
    assert!(missing.contains(">--</td>"), "{missing}");
    assert!(!missing.contains("<time"), "{missing}");
}

#[test]
fn decorated_columns_publish_their_own_stylesheet() {
    let decorated = render(&BadgeColumn::make("status"), json!({"status": "open"}));
    assert!(!decorated.assets().descriptors().is_empty());

    let plain = render(&TextColumn::make("name"), json!({"name": "Ada"}));
    assert!(plain.assets().descriptors().is_empty());
}

#[test]
fn a_cell_icon_is_decoration_and_stays_hidden_from_assistive_technology() {
    let html = cell(
        &TextColumn::make("name").icon(Html::text("*")).icon_after(),
        json!({"name": "Ada"}),
    );

    assert!(html.contains("Ada"), "{html}");
    assert!(
        html.contains("class=\"kxed-table-cell-icon\" aria-hidden=\"true\""),
        "{html}"
    );
    assert!(
        html.find("Ada") < html.find("kxed-table-cell-icon"),
        "{html}"
    );
}

/// 宽度、对齐、换行与排版装饰必须合成一条 style 属性。`HtmlAttributes::attr` 对同名属性
/// 是覆盖式写入，分两次写第二条会把第一条整条丢掉，列宽或对齐就会凭空消失。
#[test]
fn box_metrics_and_typography_share_a_single_style_attribute() {
    let column = TextColumn::make("name")
        .align_end()
        .width("12rem")
        .wrap()
        .text_size(crate::Size::Sm)
        .color(Color::Danger);
    let chrome = column.column();
    let record = Record::new("1", json!({"name": "Ada"}));
    let base = ClosureCtx::empty();
    let ctx = base.for_record(record.value());

    let cell = HtmlTd::new()
        .with_attributes(chrome.cell_attributes(&ctx))
        .to_html()
        .into_string();
    assert!(
        cell.contains(
            "style=\"text-align:end;width:12rem;white-space:normal;font-size:var(--kxed-font-size-xs);color:var(--kxed-danger-text)\""
        ),
        "{cell}"
    );
    assert_eq!(cell.matches("style=").count(), 1, "{cell}");

    let header = HtmlTh::new()
        .with_attributes(chrome.header_attributes(&ctx))
        .to_html()
        .into_string();
    assert!(
        header.contains("style=\"text-align:end;width:12rem;white-space:normal\""),
        "{header}"
    );
    assert!(!header.contains("--kxed-danger"), "{header}");

    let summary = HtmlTd::new()
        .with_attributes(chrome.summary_attributes(&ctx))
        .to_html()
        .into_string();
    assert!(
        summary.contains("style=\"text-align:end;width:12rem;white-space:normal\""),
        "{summary}"
    );
}

/// 说明文字按行求值并与取值一样转义：它来自记录，不是服务端写死的模板，
/// 每一行读到的都是自己那一条。
#[tokio::test]
async fn cell_descriptions_come_from_the_record_and_stay_escaped() {
    let html = table_html(
        TextColumn::make("name")
            .description_above(|ctx: &ClosureCtx| cell_text(ctx.get("team.name")))
            .description_below(|ctx: &ClosureCtx| cell_text(ctx.get("note"))),
    )
    .await;

    assert!(
        html.contains("<div class=\"kxed-table-description\">team alpha</div>"),
        "{html}"
    );
    assert!(
        html.contains("<div class=\"kxed-table-description\">team beta</div>"),
        "{html}"
    );
    assert!(html.contains("&lt;b&gt;bold&lt;/b&gt;"), "{html}");
    assert!(!html.contains("<b>bold</b>"), "{html}");
}

/// 一张两行的表，用来证明按行求值的装饰确实拿到了自己那一条记录。
async fn table_html(column: impl TableColumn) -> String {
    let rows = vec![
        json!({"id": 1, "name": "Ada", "team": {"name": "team alpha"}, "note": "<b>bold</b>"}),
        json!({"id": 2, "name": "Lin", "team": {"name": "team beta"}, "note": ""}),
    ];
    let mut state = TableState::new("demo", Arc::new(MemoryRecords::new(rows)))
        .with_defaults(TableQuery::new().with_per_page(5));
    state.read_location("/demo", None);
    state.load().await;
    let html = Table::make(&state)
        .column(column)
        .render_schema(&ClosureCtx::empty())
        .into_string();
    crate::csp_subset::assert_csp_subset(&html);
    html
}
