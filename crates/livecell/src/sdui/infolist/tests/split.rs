//! Split 布局：列宽权重、折行开关，以及 entry 与任意 schema 组件混排。

use super::{Render, strip_kx_anchors};
use crate::sdui::infolist::{Infolist, Split, TextEntry};
use crate::sdui::{ElementKind, SchemaComponentExt};
use serde_json::json;

#[test]
fn split_columns_carry_their_weight_as_a_grid_span() {
    let html = strip_kx_anchors(
        &Split::make()
            .weighted(
                3,
                Infolist::make(json!({"name": "kxed"})).entry(TextEntry::make("name")),
            )
            .view("side")
            .render_to_string(),
    );

    let split = ElementKind::INFOLIST_SPLIT.default_classes();
    assert!(html.starts_with(&format!(
        "<div class=\"{split}\" style=\"--kxed-cols-md:4\">"
    )));
    assert!(html.contains(
        "<div style=\"--kxed-span-md:3\"><dl class=\"kxed-infolist\" data-kxed-surface=\"auto\">"
    ));
    assert!(html.contains(">kxed</dd>"));
    assert!(html.ends_with("<div>side</div></div>"));
}

#[test]
fn an_entry_column_brings_its_own_definition_list() {
    let html = strip_kx_anchors(
        &Split::make()
            .entry(TextEntry::make("email"))
            .render_to_string(),
    );

    assert!(html.contains(concat!(
        "<div><dl class=\"kxed-infolist\" data-kxed-surface=\"plain\"><div class=\"kxed-infolist-entry\">",
        "<dt class=\"kxed-infolist-entry-label\">Email</dt>"
    )));
}

#[test]
fn a_split_without_wrapping_pins_every_column_to_one_row() {
    let html = strip_kx_anchors(
        &Split::make()
            .weighted(2, Infolist::make(json!({})))
            .view("b")
            .no_wrap()
            .render_to_string(),
    );

    assert!(html.contains("style=\"grid-template-columns:repeat(3,minmax(0,1fr))\""));
    assert!(html.contains("<div style=\"grid-column:span 2\">"));
    assert!(html.contains("<div style=\"grid-column:span 1\">b</div>"));
}

/// entry 列以外层求值根为记录：Split 自己不换根，因此能排在任何 schema 上下文里。
#[test]
fn split_entries_read_the_surrounding_evaluation_root() {
    let context = Render::new(json!({"email": "a@b.c"}));
    let html = strip_kx_anchors(
        &Split::make()
            .entries([TextEntry::make("email")])
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">a@b.c</dd>"));
}

#[test]
fn split_stylesheet_aligns_parent_and_child_breakpoints_at_md_and_respects_container_queries() {
    let split_css = include_str!("../../../../assets/split.css");
    let layout_css: String = include_str!("../../../../assets/layout.css")
        .split_whitespace()
        .collect();

    assert!(
        !split_css.contains("@media (width >= 48rem)"),
        "split.css 不得在 48rem 提前展开父网格导致与 62rem 子跨度错位"
    );
    assert!(
        split_css.contains("@media (width >= 62rem)"),
        "split.css 必须在 62rem（md）断点与子跨度同步切换"
    );
    assert!(
        split_css.contains("@container kxed (width < 62rem)")
            && split_css.contains("@container kxed (width >= 62rem)"),
        "split.css 必须在 kxed 尺寸容器内以容器宽度为准"
    );
    assert!(
        layout_css.contains(".kxed-grid,.kxed-infolist-split{"),
        "layout.css 必须让 .kxed-infolist-split 与 .kxed-grid 共享同一套断点与容器查询规则"
    );
}
