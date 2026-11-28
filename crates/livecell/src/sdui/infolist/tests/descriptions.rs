//! Descriptions 形态：只改 `<dl>` 的 class 与 CSS 变量，条目 DOM 与默认形态不变。

use super::super::{DescriptionsLayout, Infolist, TextEntry};
use crate::sdui::json_view::JsonEntry;
use crate::sdui::schema::{Size, Surface};
use crate::sdui::table::TableDensity;
use serde_json::json;

fn descriptions(build: impl FnOnce(Infolist) -> Infolist) -> crate::sdui::Html {
    build(Infolist::make(json!({"name": "kxed", "plan": "pro"})))
        .entry(TextEntry::make("name"))
        .entry(TextEntry::make("plan"))
        .render()
}

fn styled(html: &crate::sdui::Html) -> bool {
    format!("{:?}", html.assets().descriptors()).contains("descriptions")
}

#[test]
fn the_default_infolist_keeps_its_plain_markup_and_asset_set() {
    let html = descriptions(|infolist| infolist);
    assert!(html
        .__rendered()
        .starts_with("<dl class=\"kxed-infolist\" data-kxed-surface=\"auto\">"));
    assert!(!styled(&html));
    assert!(!styled(&descriptions(|infolist| infolist
        .size(Size::Md)
        .layout(DescriptionsLayout::Vertical))));
}

#[test]
fn card_surface_and_horizontal_are_attributes_and_classes_and_density_is_the_shared_attribute() {
    let html = descriptions(|infolist| {
        infolist
            .surface(Surface::Card)
            .horizontal()
            .density(TableDensity::Small)
    });
    assert!(html.__rendered().starts_with("<dl class=\"kxed-infolist kxed-infolist-horizontal\" data-density=\"small\" data-kxed-surface=\"card\">"), "{}", html.__rendered());
    assert!(html.__rendered().contains("<dt class=\"kxed-infolist-entry-label\">Name</dt><dd class=\"kxed-infolist-entry-value\">kxed</dd>"));
    assert!(styled(&html));
    assert!(format!("{:?}", html.assets().descriptors()).contains("table-view"));
    assert!(descriptions(|infolist| infolist.size(Size::Lg))
        .__rendered()
        .starts_with(
            "<dl class=\"kxed-infolist\" data-kxed-size=\"lg\" data-kxed-surface=\"auto\">"
        ));
}

#[test]
fn card_cells_take_the_table_density_and_default_to_middle() {
    let rendered = |density: Option<TableDensity>| {
        descriptions(|infolist| match density {
            Some(density) => infolist.surface(Surface::Card).density(density),
            None => infolist.surface(Surface::Card),
        })
        .into_string()
    };
    assert!(rendered(None).starts_with(
        "<dl class=\"kxed-infolist\" data-density=\"middle\" data-kxed-surface=\"card\">"
    ));
    assert!(rendered(Some(TableDensity::Large)).starts_with(
        "<dl class=\"kxed-infolist\" data-density=\"large\" data-kxed-surface=\"card\">"
    ));
}

#[test]
fn breakpoint_columns_and_label_width_become_css_variables() {
    let html = descriptions(|infolist| {
        infolist
            .columns(1)
            .columns_md(3)
            .horizontal()
            .label_width("10rem")
    });
    assert!(html.__rendered().starts_with("<dl class=\"kxed-infolist kxed-infolist-horizontal kxed-infolist-columns\" data-kxed-surface=\"auto\" style=\"--kxed-cols:1;--kxed-cols-md:3;--kxed-infolist-label-width:10rem\">"));
    assert!(styled(&html));
}

#[test]
fn an_unsafe_label_width_is_dropped() {
    let html = descriptions(|infolist| infolist.label_width("10rem;background:url(x)"));
    assert!(!html.__rendered().contains("style="));
    assert!(!html.__rendered().contains("url("));
    assert!(!styled(&html));
}

#[test]
fn json_entries_render_a_read_only_tree_inside_the_list() {
    let html = Infolist::make(json!({"meta": {"tags": ["a", "b"]}}))
        .entry(JsonEntry::make("meta"))
        .render()
        .into_string();
    assert!(html.contains("<dt class=\"kxed-infolist-entry-label\">Meta</dt>"));
    assert!(html.contains("class=\"kxed-json\" role=\"group\" aria-label=\"Meta\""));
    assert!(html.contains("data-json-path=\"$.tags[1]\""));
}
