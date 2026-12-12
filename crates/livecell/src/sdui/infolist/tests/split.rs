//! Split 布局：列宽权重、折行开关，以及 entry 与任意 schema 组件混排。

use super::{strip_kx_anchors, Render};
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
