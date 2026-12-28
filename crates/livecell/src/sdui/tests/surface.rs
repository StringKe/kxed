//! 容器外观：六种容器的根元素都写 `data-kxed-surface`，缺省是 `auto`；降级由 CSS 完成，渲染结果不随嵌套变化。

use crate::sdui::layouts::{Collapse, CollapsePanel, Fieldset, Section, Tab, Tabs};
use crate::sdui::{Card, Infolist, Surface, TextEntry, render_with_assets};
use serde_json::json;

const ALL: [Surface; 5] = [
    Surface::Auto,
    Surface::Card,
    Surface::Plain,
    Surface::Filled,
    Surface::Separated,
];

fn surface_of(html: &str) -> &str {
    let (_, tail) = html
        .split_once("data-kxed-surface=\"")
        .unwrap_or_else(|| panic!("缺少 data-kxed-surface: {html}"));
    tail.split('"').next().unwrap()
}

fn expect_each(render: impl Fn(Surface) -> String) {
    for surface in ALL {
        let html = render(surface);
        assert_eq!(surface_of(&html), surface.name(), "{html}");
    }
}

#[test]
fn surface_names_are_the_wire_values() {
    let names: Vec<_> = ALL.iter().map(|surface| surface.name()).collect();
    assert_eq!(names, ["auto", "card", "plain", "filled", "separated"]);
    assert_eq!(Surface::default(), Surface::Auto);
}

#[test]
fn section_writes_each_surface_on_both_shells() {
    expect_each(|surface| Section::make("A").surface(surface).render_to_string());
    expect_each(|surface| {
        Section::make("A")
            .collapsible()
            .surface(surface)
            .render_to_string()
    });
    assert_eq!(surface_of(&Section::make("A").render_to_string()), "auto");
}

#[test]
fn fieldset_writes_each_surface_and_compact_is_a_class() {
    expect_each(|surface| Fieldset::make("A").surface(surface).render_to_string());
    let compact = Fieldset::make("A").compact().render_to_string();
    assert!(compact.contains("kxed-fieldset-compact"), "{compact}");
    let plain = Fieldset::make("A").render_to_string();
    assert!(!plain.contains("kxed-fieldset-compact"), "{plain}");
    assert_eq!(surface_of(&plain), "auto");
}

#[test]
fn card_writes_each_surface() {
    expect_each(|surface| Card::make().surface(surface).render_to_string());
    assert_eq!(surface_of(&Card::make().render_to_string()), "auto");
}

#[test]
fn collapse_writes_each_surface() {
    let collapse = |surface| {
        Collapse::make("faq")
            .panel(CollapsePanel::make("a", "A"))
            .surface(surface)
            .render_to_string()
    };
    expect_each(collapse);
    let default = Collapse::make("faq")
        .panel(CollapsePanel::make("a", "A"))
        .render_to_string();
    assert_eq!(surface_of(&default), "plain");
}

#[test]
fn tabs_surface_is_independent_of_the_card_tab_strip() {
    let tabs = |surface| {
        Tabs::make("t")
            .tabs([Tab::make("A")])
            .surface(surface)
            .render_to_string()
    };
    expect_each(tabs);
    let card_strip = Tabs::make("t")
        .tabs([Tab::make("A")])
        .card()
        .render_to_string();
    assert_eq!(surface_of(&card_strip), "auto");
    assert!(card_strip.contains("kxed-tabs-card"), "{card_strip}");
    let plain_line = tabs(Surface::Plain);
    assert!(!plain_line.contains("kxed-tabs-card"), "{plain_line}");

    let compact_contained = Tabs::make("t")
        .tabs([Tab::make("A")])
        .compact()
        .contained()
        .surface(Surface::Plain)
        .render_to_string();
    assert_eq!(surface_of(&compact_contained), "plain");
    assert!(
        compact_contained.contains("kxed-tabs-compact"),
        "{compact_contained}"
    );
    assert!(
        compact_contained.contains("kxed-tabs-contained"),
        "{compact_contained}"
    );
}

#[test]
fn infolist_writes_each_surface_and_only_the_cell_surfaces_load_the_cell_sheet() {
    let render = |surface: Option<Surface>| {
        render_with_assets(|sink| {
            let list = Infolist::make(json!({"name": "kxed"})).entry(TextEntry::make("name"));
            match surface {
                Some(surface) => sink.render(list.surface(surface)),
                None => sink.render(list),
            }
        })
    };
    for surface in ALL {
        let (html, assets) = render(Some(surface));
        assert_eq!(surface_of(&html), surface.name());
        let cells = matches!(surface, Surface::Card | Surface::Filled);
        let sheet = format!("{:?}", assets.items()).contains("descriptions");
        assert_eq!(sheet, cells, "{surface:?}");
        assert_eq!(
            html.contains("data-density=\"middle\""),
            cells,
            "{surface:?}"
        );
    }
    assert_eq!(surface_of(&render(None).0), "auto");
}
