use super::{
    BadgeColumn, PreparedColumn, ProgressColumn, RatingColumn, TableColumn, TagListColumn,
    TextColumn, cell_text,
};
use crate::sdui::table::Table;
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::{MemoryRecords, Record};
use crate::sdui::table::state::TableState;
use crate::sdui::{
    Badge, ClosureCtx, Color, Lazy, PreEscaped, RenderSink, SchemaComponent, SchemaComponentExt,
    ViewAsset, push_assets, render_to_string, render_with_assets,
};
use serde_json::{Value, json};
use std::sync::Arc;

/// 与 `table::render` 里的单元格组装同形：`<td>` 属性来自 chrome，内容来自列自己，悬停说明包在内容外。
/// 装饰同时落在几处，只看内容会漏掉说明与语义色。
fn render(column: &dyn TableColumn, value: Value) -> (String, kxed_view::Assets) {
    let record = Record::new("1", value);
    let base = ClosureCtx::empty();
    let ctx = base.for_record(record.value());
    let chrome = column.column();
    let prepared = PreparedColumn::new(chrome, ctx, &record, "$table.demo");
    let (html, assets) = render_with_assets(|sink| {
        push_assets(sink, &chrome.assets);
        let attrs = chrome.cell_attributes(&ctx);
        let body = Lazy(|s: &mut RenderSink<'_>| {
            prepared.wrap_cell_tooltip(
                Lazy(|inner: &mut RenderSink<'_>| column.cell(&prepared, inner)),
                s,
            );
        });
        sink.render(crate::view! { <td ..&attrs>{&body}</td> });
    });
    (
        crate::sdui::table::tests::support::strip_kx_anchors(&html),
        assets,
    )
}

pub(super) fn cell(column: &dyn TableColumn, value: Value) -> String {
    let (html, _) = render(column, value);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

#[test]
fn character_truncation_keeps_code_points_whole_and_publishes_the_full_text() {
    let html = cell(
        &TextColumn::make("note").limit(4),
        json!({"note": "中文字符串测试"}),
    );

    assert!(html.contains(">中文字符...</span>"), "{html}");
    assert!(
        html.contains("data-kxed-tooltip-text=\"中文字符串测试\""),
        "{html}"
    );
    assert!(!html.contains(" title="), "{html}");
}

#[test]
fn word_truncation_runs_before_the_affixes_so_they_are_never_cut() {
    let html = cell(
        &TextColumn::make("bio").words(2).prefix("[").suffix("]"),
        json!({"bio": "alpha beta gamma delta"}),
    );

    assert!(html.contains(">[alpha beta...]</span>"), "{html}");
    assert!(
        html.contains("data-kxed-tooltip-text=\"alpha beta gamma delta\""),
        "{html}"
    );
}

#[test]
fn an_untruncated_value_gets_no_tooltip_and_an_explicit_tooltip_wins() {
    let short = cell(&TextColumn::make("note").limit(40), json!({"note": "ok"}));
    assert!(!short.contains("data-kxed-tooltip-text="), "{short}");
    assert!(!short.contains("role=\"tooltip\""), "{short}");
    assert!(short.contains(">ok</td>"), "{short}");

    let tooltip = cell(
        &TextColumn::make("note").limit(2).tooltip("说明"),
        json!({"note": "overflowing"}),
    );
    assert!(
        tooltip.contains("data-kxed-tooltip-text=\"说明\""),
        "{tooltip}"
    );
    assert!(
        !tooltip.contains("data-kxed-tooltip-text=\"overflowing\""),
        "{tooltip}"
    );
    assert!(!tooltip.contains(" title="), "{tooltip}");
}

#[test]
fn a_truncating_column_wraps_the_value_and_always_publishes_the_full_text() {
    let html = cell(
        &TextColumn::make("token").truncate().copyable(),
        json!({"token": "abc"}),
    );
    assert!(
        html.contains("<span data-kxed-tooltip-text=\"abc\" class=\"kxed-table-truncate\"><span class=\"kxed-table-truncate-text\">abc</span>"),
        "{html}"
    );
    assert!(html.contains("data-livecell-copy=\"abc\""), "{html}");

    let limited = cell(
        &TextColumn::make("note").limit(4).truncate(),
        json!({"note": "中文字符串测试"}),
    );
    assert!(limited.contains(">中文字符...</span>"), "{limited}");
    assert!(
        limited.contains("data-kxed-tooltip-text=\"中文字符串测试\""),
        "{limited}"
    );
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
    assert!(html.contains("data-kxed-copy-button"), "{html}");
    assert!(html.contains("data-kxed-size=\"sm\""), "{html}");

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
            .weight(crate::sdui::infolist::EntryWeight::Bold),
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
fn monospace_text_column_uses_the_mono_font_token() {
    let html = cell(&TextColumn::make("id").monospace(), json!({"id": "a1b2"}));
    assert!(html.contains("font-family:var(--kxed-font-mono)"), "{html}");
    let plain = cell(&TextColumn::make("id"), json!({"id": "a1b2"}));
    assert!(!plain.contains("font-family"), "{plain}");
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
    let column = ProgressColumn::make("done").maximum(50.0).with_value();
    let html = cell(&column, json!({"done": 75}));

    assert!(html.contains("role=\"progressbar\""), "{html}");
    assert!(html.contains("aria-valuenow=\"75\""), "{html}");
    assert!(html.contains("aria-valuemax=\"50\""), "{html}");
    assert!(html.contains("aria-valuemin=\"0\""), "{html}");
    assert!(html.contains("style=\"--kxed-progress:100%\""), "{html}");
    assert!(html.contains("class=\"kxed-table-progress-bar\""), "{html}");
}

#[test]
fn a_progress_reading_carries_its_unit() {
    let column = ProgressColumn::make("share").value_suffix("%").with_value();
    let html = cell(&column, json!({"share": 100}));

    assert!(html.contains("aria-valuetext=\"100%\""), "{html}");
    assert!(html.contains(">100%</span>"), "{html}");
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
fn decorated_columns_publish_their_own_stylesheet() {
    let (_, decorated_assets) = render(&BadgeColumn::make("status"), json!({"status": "open"}));
    assert!(!decorated_assets.is_empty());

    let (_, plain_assets) = render(&TextColumn::make("name"), json!({"name": "Ada"}));
    assert!(plain_assets.is_empty());
}

#[test]
fn a_cell_icon_is_decoration_and_stays_hidden_from_assistive_technology() {
    let html = cell(
        &TextColumn::make("name")
            .icon(PreEscaped("*".to_string()))
            .icon_after(),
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

/// 宽度、对齐、换行与排版装饰必须合成一条 style 属性。`AttrBag::attr` 对同名属性是覆盖式写入，分两次写第二条会把第一条整条丢掉，列宽或对齐就会凭空消失。
#[test]
fn box_metrics_and_typography_share_a_single_style_attribute() {
    let column = TextColumn::make("name")
        .align_end()
        .width("12rem")
        .wrap()
        .text_size(crate::sdui::Size::Xs)
        .color(Color::Danger);
    let chrome = column.column();
    let record = Record::new("1", json!({"name": "Ada"}));
    let base = ClosureCtx::empty();
    let ctx = base.for_record(record.value());

    let cell = render_to_string(|sink| {
        let attrs = chrome.cell_attributes(&ctx);
        sink.render(crate::view! { <td ..&attrs></td> });
    });
    assert!(
        cell.contains(
            "style=\"text-align:end;width:12rem;white-space:normal;font-size:var(--kxed-font-size-xs);color:var(--kxed-danger-text)\""
        ),
        "{cell}"
    );
    assert_eq!(cell.matches("style=").count(), 1, "{cell}");

    let header = render_to_string(|sink| {
        let attrs = chrome.header_attributes(&ctx);
        sink.render(crate::view! { <th ..&attrs></th> });
    });
    assert!(
        header.contains("style=\"text-align:end;width:12rem;white-space:normal\""),
        "{header}"
    );
    assert!(!header.contains("--kxed-danger"), "{header}");

    let summary = render_to_string(|sink| {
        let attrs = chrome.summary_attributes(&ctx);
        sink.render(crate::view! { <td ..&attrs></td> });
    });
    assert!(
        summary.contains("style=\"text-align:end;width:12rem;white-space:normal\""),
        "{summary}"
    );
}

/// 说明文字按行求值并与取值一样转义：它来自记录，不是服务端写死的模板，每一行读到的都是自己那一条。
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
        .render_schema_to_string(&ClosureCtx::empty());
    crate::sdui::csp_subset::assert_csp_subset(&html);
    crate::sdui::table::tests::support::strip_kx_anchors(&html)
}

#[tokio::test]
async fn text_column_html_with_bubbles_and_deduplicates_child_component_assets() {
    let rows = vec![
        json!({"id": 1, "tags": ["VIP", "KYC"]}),
        json!({"id": 2, "tags": ["New", "Promo"]}),
    ];
    let mut state = TableState::new("demo", Arc::new(MemoryRecords::new(rows)))
        .with_defaults(TableQuery::new().with_per_page(5));
    state.read_location("/demo", None);
    state.load().await;

    let column = TextColumn::make("tags").html_with(|ctx, sink| {
        let Some(tags) = ctx.get("tags").and_then(Value::as_array) else {
            return;
        };
        for (index, tag) in tags.iter().enumerate() {
            let label = cell_text(Some(tag));
            let color = if index == 0 {
                Color::Success
            } else {
                Color::Info
            };
            Badge::make(label).color(color).render_schema(ctx, sink);
        }
    });

    let (raw_html, assets) = Table::make(&state)
        .column(column)
        .render_schema_with_assets(&ClosureCtx::empty());
    crate::sdui::csp_subset::assert_csp_subset(&raw_html);
    let html = crate::sdui::table::tests::support::strip_kx_anchors(&raw_html);

    assert_eq!(html.matches("kxed-badge").count(), 4, "{html}");
    for expected in ["VIP", "KYC", "New", "Promo"] {
        assert!(html.contains(expected), "missing badge {expected}: {html}");
    }

    let data_display_count = assets
        .iter()
        .filter(|asset| {
            matches!(
                asset,
                ViewAsset::StyleSheet { href, .. } if href.ends_with("/data-display.css")
            )
        })
        .count();
    assert_eq!(
        data_display_count,
        1,
        "expected data-display.css once after dedup, got assets: {:?}",
        assets.items()
    );
}

#[test]
fn text_column_html_keeps_existing_signature_and_behavior() {
    let html = cell(
        &TextColumn::make("name").html(|ctx: &ClosureCtx| {
            PreEscaped(format!("<strong>{}</strong>", cell_text(ctx.get("name"))))
        }),
        json!({"name": "Ada"}),
    );

    assert!(html.contains("<strong>Ada</strong>"), "{html}");
}

#[tokio::test]
async fn text_column_subtitle_field_merges_primary_and_secondary_fields_without_closures() {
    let rows = vec![
        json!({
            "id": 1,
            "name": "Alice",
            "merchant": {"code": "M-1001"},
        }),
        json!({
            "id": 2,
            "name": "Bob",
            "merchant": {"code": ""},
        }),
        json!({
            "id": 3,
            "name": "Carol",
            "merchant": {"code": "<script>x</script>"},
        }),
    ];
    let mut state = TableState::new("merchants", Arc::new(MemoryRecords::new(rows)))
        .with_defaults(TableQuery::new().with_per_page(5));
    state.read_location("/merchants", None);
    state.load().await;

    let (raw_html, _) = Table::make(&state)
        .column(
            TextColumn::make("name")
                .subtitle_field("merchant.code")
                .description_monospace(),
        )
        .render_schema_with_assets(&ClosureCtx::empty());
    crate::sdui::csp_subset::assert_csp_subset(&raw_html);
    let html = crate::sdui::table::tests::support::strip_kx_anchors(&raw_html);

    assert!(html.contains("Alice"), "{html}");
    assert!(
        html.contains("<div class=\"kxed-table-description\" data-kxed-monospace>M-1001</div>"),
        "{html}"
    );
    assert!(html.contains("&lt;script&gt;x&lt;/script&gt;"), "{html}");
    assert!(!html.contains("<script>"), "{html}");
    // 第二行副字段为空，只渲染 2 个副标题 div
    assert_eq!(html.matches("kxed-table-description").count(), 2, "{html}");
}

#[test]
fn tag_list_column_renders_arrays_delimited_strings_colors_limit_and_empty_placeholder() {
    let from_array = cell(
        &TagListColumn::make("tags")
            .color_for("VIP", Color::Success)
            .max_tags(2),
        json!({"tags": ["VIP", "KYC", "New", "Promo"]}),
    );
    assert!(from_array.contains("kxed-table-tag-list"), "{from_array}");
    assert!(
        from_array.contains("kxed-badge kxed-color-success") && from_array.contains(">VIP</span>"),
        "{from_array}"
    );
    assert!(from_array.contains(">KYC</span>"), "{from_array}");
    assert!(
        from_array.contains("data-kxed-tag-overflow=\"true\"")
            && from_array.contains("title=\"New, Promo\"")
            && from_array.contains(">+2</span>"),
        "{from_array}"
    );
    assert!(!from_array.contains(">New</span>"), "{from_array}");

    let from_csv = cell(
        &TagListColumn::make("tags"),
        json!({"tags": " alpha , , beta, <gamma> "}),
    );
    assert_eq!(
        from_csv.matches("class=\"kxed-badge\"").count(),
        3,
        "{from_csv}"
    );
    assert!(from_csv.contains(">alpha</span>"), "{from_csv}");
    assert!(from_csv.contains(">beta</span>"), "{from_csv}");
    assert!(from_csv.contains(">&lt;gamma&gt;</span>"), "{from_csv}");
    assert!(!from_csv.contains("<gamma>"), "{from_csv}");

    let custom_sep = cell(
        &TagListColumn::make("tags").separator("|"),
        json!({"tags": "us-east | eu-west"}),
    );
    assert_eq!(
        custom_sep.matches("class=\"kxed-badge\"").count(),
        2,
        "{custom_sep}"
    );
    assert!(custom_sep.contains(">us-east</span>"), "{custom_sep}");
    assert!(custom_sep.contains(">eu-west</span>"), "{custom_sep}");

    let empty = cell(
        &TagListColumn::make("tags").placeholder("无标签"),
        json!({"tags": []}),
    );
    assert!(empty.contains("无标签"), "{empty}");
    assert!(!empty.contains("kxed-badge"), "{empty}");
}
