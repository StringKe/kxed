//! 标题列取值为空的行：占位文字照常显示，行链接或列自己的链接仍在，并带读屏读得出的名称。

use super::support::{Render, strip_kx_anchors};
use crate::sdui::table::column::{BooleanColumn, NumberColumn, TableColumn};
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::table::{Table, TextColumn};
use crate::sdui::{
    BadgeColumn, ClosureCtx, ColorColumn, DateColumn, IconColumn, ImageColumn, JsonColumn,
    MoneyColumn, PreEscaped, ProgressColumn, RatingColumn, SchemaComponentExt,
};
use serde_json::{Value, json};
use std::sync::Arc;

const LINK: &str = "<a class=\"kxed-link kxed-table-empty-link\" aria-label=\"Open row: 7\" data-kxed-row-link=\"\" data-livecell-navigate=\"\" href=\"/orders/7\"><span class=\"kxed-cell-empty\">—</span></a>";

async fn table(record: Value, build: impl FnOnce(Table) -> Table) -> String {
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(vec![record])));
    state.load().await;
    strip_kx_anchors(&build(Table::make(&state)).render_schema_to_string(&Render::empty().ctx()))
}

fn linked(table: Table) -> Table {
    table.record_url(|ctx: &ClosureCtx<'_>| format!("/orders/{}", ctx.get("id").unwrap()))
}

fn blank_columns() -> Vec<(&'static str, Box<dyn TableColumn>)> {
    let icon = || PreEscaped("<svg></svg>".to_string());
    vec![
        ("text", Box::new(TextColumn::make("v"))),
        ("text badge", Box::new(TextColumn::make("v").badge())),
        (
            "text decorated",
            Box::new(TextColumn::make("v").limit(4).prefix("#").copyable()),
        ),
        (
            "text formatted",
            Box::new(TextColumn::make("v").format_state_using(|_: &ClosureCtx<'_>| "")),
        ),
        (
            "text html",
            Box::new(TextColumn::make("v").html(|_: &ClosureCtx<'_>| PreEscaped(String::new()))),
        ),
        (
            "text html_with",
            Box::new(TextColumn::make("v").html_with(|_, _| {})),
        ),
        ("badge", Box::new(BadgeColumn::make("v"))),
        ("boolean", Box::new(BooleanColumn::make("v"))),
        ("date", Box::new(DateColumn::make("v"))),
        (
            "date formatted",
            Box::new(DateColumn::make("v").format_state_using(|_: &ClosureCtx<'_>| "")),
        ),
        ("number", Box::new(NumberColumn::make("v"))),
        ("money", Box::new(MoneyColumn::make("v"))),
        ("progress", Box::new(ProgressColumn::make("v"))),
        ("rating", Box::new(RatingColumn::make("v"))),
        (
            "icon",
            Box::new(IconColumn::make("v").boolean(icon(), icon())),
        ),
        ("image", Box::new(ImageColumn::make("v"))),
        ("color", Box::new(ColorColumn::make("v"))),
        ("json", Box::new(JsonColumn::make("v"))),
    ]
}

#[tokio::test]
async fn every_display_column_keeps_a_named_row_link_when_its_value_is_empty() {
    for (name, column) in blank_columns() {
        let html = table(json!({"id": 7, "v": null}), |t| linked(t).column(column)).await;
        assert_eq!(html.matches(LINK).count(), 1, "{name}: {html}");
        assert_eq!(html.matches("href=\"/orders/7\"").count(), 1, "{name}");
    }
}

#[tokio::test]
async fn without_a_row_link_an_empty_value_stays_plain() {
    for (name, column) in blank_columns() {
        let html = table(json!({"id": 7, "v": null}), |t| t.column(column)).await;
        assert!(!html.contains("<a "), "{name}: {html}");
        assert!(!html.contains("Open row"), "{name}: {html}");
    }
}

#[tokio::test]
async fn whitespace_and_blank_placeholders_still_leave_something_to_click() {
    let spaces = table(json!({"id": 7, "v": "  "}), |t| {
        linked(t).column(TextColumn::make("v"))
    })
    .await;
    assert!(spaces.contains(LINK), "{spaces}");
    let blank = table(json!({"id": 7}), |t| {
        linked(t).column(TextColumn::make("v").placeholder(""))
    })
    .await;
    assert!(blank.contains(LINK), "{blank}");
    let custom = table(json!({"id": 7}), |t| {
        linked(t).column(TextColumn::make("v").placeholder("未填写"))
    })
    .await;
    assert!(
        custom.contains("aria-label=\"Open row: 7\"") && custom.contains(">未填写</span></a>"),
        "{custom}"
    );
}

#[tokio::test]
async fn a_text_computed_from_an_empty_value_keeps_its_own_link_name() {
    let html = table(json!({"id": 7}), |t| {
        linked(t).column(TextColumn::make("v").format_state_using(|_: &ClosureCtx<'_>| "匿名"))
    })
    .await;
    assert!(html.contains("href=\"/orders/7\">匿名</a>"), "{html}");
    assert!(!html.contains("Open row"), "{html}");
    assert!(!html.contains("kxed-table-empty-link"), "{html}");
}

/// 有取值但没有图标的格子承接行链接时写出取值的叫法；不承接时仍然留空。
#[tokio::test]
async fn an_icon_column_without_a_glyph_links_through_its_label() {
    let column = || {
        IconColumn::make("v").boolean(
            PreEscaped("<svg></svg>".to_string()),
            PreEscaped(String::new()),
        )
    };
    let html = table(json!({"id": 7, "v": false}), |t| linked(t).column(column())).await;
    assert!(html.contains("href=\"/orders/7\">No</a>"), "{html}");
    let plain = table(json!({"id": 7, "v": false}), |t| t.column(column())).await;
    assert!(
        plain.contains("<td class=\"kxed-table-cell\"></td>"),
        "{plain}"
    );
}

#[tokio::test]
async fn a_row_action_on_an_empty_title_is_a_named_button() {
    let html = table(json!({"id": 7}), |t| {
        t.record_action("open").column(TextColumn::make("v"))
    })
    .await;
    let at = html.find("data-livecell-click=\"open\"").expect("button");
    let tag = &html[html[..at].rfind("<button").unwrap()..];
    let tag = &tag[..tag.find('>').unwrap()];
    assert!(tag.contains("aria-label=\"Open row: 7\""), "{html}");
    assert!(tag.contains("kxed-table-empty-link"), "{html}");
}

#[tokio::test]
async fn only_the_title_column_carries_the_link() {
    let html = table(json!({"id": 7, "name": "Ada"}), |t| {
        linked(t)
            .stacked_on_narrow()
            .column(TextColumn::make("v"))
            .column(TextColumn::make("name").record_title())
    })
    .await;
    assert!(html.contains("href=\"/orders/7\">Ada</a>"), "{html}");
    assert_eq!(html.matches("<a ").count(), 1, "{html}");
}

/// 列自己的地址优先于行链接，与有取值时一致；没有行链接的表同样保留。
#[tokio::test]
async fn an_empty_title_keeps_the_link_of_its_own_column() {
    // 列自己的地址不是整行的入口。
    let own = LINK
        .replace("/orders/7", "/players/9")
        .replace(" data-kxed-row-link=\"\"", "");
    for with_row_link in [false, true] {
        let build = |t: Table| if with_row_link { linked(t) } else { t };
        let columns: Vec<(&str, Box<dyn TableColumn>)> = vec![
            ("text", Box::new(TextColumn::make("v").url("/players/9"))),
            (
                "text html_with",
                Box::new(TextColumn::make("v").html_with(|_, _| {}).url("/players/9")),
            ),
            ("badge", Box::new(BadgeColumn::make("v").url("/players/9"))),
            (
                "number",
                Box::new(NumberColumn::make("v").url("/players/9")),
            ),
        ];
        for (name, column) in columns {
            let html = table(json!({"id": 7}), |t| build(t).column(column)).await;
            assert_eq!(html.matches(own.as_str()).count(), 1, "{name}: {html}");
            assert!(!html.contains("href=\"/orders/7\""), "{name}: {html}");
        }
        let filled = table(json!({"id": 7, "v": "Ada"}), |t| {
            build(t).column(TextColumn::make("v").url("/players/9"))
        })
        .await;
        assert!(filled.contains("href=\"/players/9\">Ada</a>"), "{filled}");
        assert!(!filled.contains("Open row"), "{filled}");
    }
}

#[tokio::test]
async fn an_unusable_column_url_falls_back_to_the_row_link() {
    for url in ["", "javascript:alert(1)"] {
        let html = table(json!({"id": 7}), |t| {
            linked(t).column(TextColumn::make("v").url(url))
        })
        .await;
        assert!(html.contains(LINK), "{url}: {html}");
        let bare = table(json!({"id": 7}), |t| {
            t.column(TextColumn::make("v").url(url))
        })
        .await;
        assert!(!bare.contains("<a "), "{url}: {bare}");
    }
}

#[tokio::test]
async fn an_empty_column_url_outside_the_title_stays_plain() {
    let html = table(json!({"id": 7, "name": "Ada"}), |t| {
        t.column(TextColumn::make("name"))
            .column(TextColumn::make("v").url("/players/9"))
    })
    .await;
    assert!(!html.contains("/players/9"), "{html}");
    assert!(
        html.contains("<span class=\"kxed-cell-empty\">—</span></td>"),
        "{html}"
    );
}

/// 非标题的布尔列自带地址时空值仍是链接，但点击区只有占位符号，不铺满整格。
#[tokio::test]
async fn an_empty_link_outside_the_title_does_not_fill_its_cell() {
    let html = table(json!({"id": 7, "name": "Ada"}), |t| {
        t.column(TextColumn::make("name"))
            .column(BooleanColumn::make("v").url("/players/9"))
    })
    .await;
    assert!(html.contains("href=\"/players/9\""), "{html}");
    assert!(!html.contains("kxed-table-empty-link"), "{html}");
}
