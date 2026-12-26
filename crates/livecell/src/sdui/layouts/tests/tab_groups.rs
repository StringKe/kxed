use super::render_ctx;
use crate::sdui::layouts::{LocalizedLocale, LocalizedTabs, Tab, Tabs};
use crate::sdui::{Dehydrator, Schema, TextInput, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn field(name: &str) -> Schema {
    Schema::new().component(TextInput::make(name))
}

fn languages() -> Tabs {
    Tabs::make("lang").tabs([
        Tab::make("Default").schema(field("base")),
        Tab::make("Hindi").group("India").schema(field("hi")),
        Tab::make("Tamil").group("India").schema(field("ta")),
        Tab::make("Sindhi")
            .group("Pakistan")
            .disabled()
            .schema(field("sd")),
        Tab::make("Urdu").group("Pakistan").schema(field("ur")),
    ])
}

/// 从 `needle` 所在位置取出整个起始标签。
fn tag<'a>(html: &'a str, needle: &str) -> &'a str {
    let at = html
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle}: {html}"));
    let start = html[..at].rfind('<').unwrap();
    &html[start..at + html[at..].find('>').unwrap()]
}

#[test]
fn adjacent_tabs_of_one_group_share_a_named_frame_and_describe_each_tab() {
    let html = languages().render_to_string();
    assert_eq!(
        html.matches("class=\"kxed-tab-group\"").count(),
        2,
        "{html}"
    );
    assert!(tag(&html, "id=\"lang-group-1\"").contains("aria-hidden=\"true\""));
    for index in [1, 2] {
        assert!(
            tag(&html, &format!("id=\"lang-tab-{index}\""))
                .contains("aria-describedby=\"lang-group-1\""),
            "{html}"
        );
    }
    assert!(tag(&html, "id=\"lang-tab-4\"").contains("aria-describedby=\"lang-group-3\""));
    assert!(!tag(&html, "id=\"lang-tab-0\"").contains("aria-describedby"));
    assert!(html.contains("x-data=\"{active:0}\""), "{html}");
    assert!(!html.contains("kxed-tab-filter"), "{html}");

    let split = Tabs::make("split")
        .group_filter("All")
        .tabs([
            Tab::make("A").group("G"),
            Tab::make("B"),
            Tab::make("C").group("G"),
        ])
        .render_to_string();
    assert_eq!(split.matches("class=\"kxed-tab-group\"").count(), 2);
    assert_eq!(split.matches("class=\"kxed-tab-filter-item\"").count(), 2);
    assert!(split.contains("aria-controls=\"split-tab-0 split-tab-2\""));
}

#[test]
fn an_empty_group_name_renders_like_no_group() {
    let plain = Tabs::make("t").tabs([Tab::make("A"), Tab::make("B")]);
    let empty = Tabs::make("t").tabs([Tab::make("A").group(""), Tab::make("B").group("")]);
    assert_eq!(empty.render_to_string(), plain.render_to_string());
}

#[test]
fn the_group_filter_starts_on_all_tabs_and_switches_in_the_browser() {
    let html = languages().group_filter("All").render_to_string();
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(
        html.contains("x-data=\"kxedTabGroups({active:0,group:-1,own:-1})\""),
        "{html}"
    );
    assert!(html.contains("aria-pressed=\"true\" x-bind:aria-pressed=\"group === -1\""));
    assert!(html.contains("x-on:click=\"filter(0, 1)\""), "{html}");
    // 第一个页签被禁用时，切组改选下一个可用的。
    assert!(html.contains("x-on:click=\"filter(1, 4)\""), "{html}");
    assert!(html.contains("x-on:click=\"select(2, 0)\""), "{html}");
    let strip = &html[..html.find("id=\"lang-panel-0\"").unwrap()];
    assert!(!strip.contains(" hidden"), "{strip}");
}

#[test]
fn the_initial_group_hides_other_tabs_and_moves_the_selection_into_it() {
    let filtered = |group: Option<&str>| {
        languages()
            .group_filter("All")
            .active_group(group.map(str::to_owned))
            .render_to_string()
    };
    let html = filtered(Some("Pakistan"));
    assert!(
        html.contains("kxedTabGroups({active:4,group:1,own:1})"),
        "{html}"
    );
    assert!(tag(&html, "id=\"lang-tab-4\"").contains("aria-selected=\"true\""));
    assert!(tag(&html, "id=\"lang-tab-0\"").contains(" hidden"));
    let frames: Vec<bool> = html
        .match_indices("class=\"kxed-tab-group\"")
        .map(|(at, _)| html[at..at + html[at..].find('>').unwrap()].contains(" hidden"))
        .collect();
    assert_eq!(frames, [true, false], "{html}");
    for name in ["base", "hi", "ta", "sd", "ur"] {
        assert!(html.contains(&format!("name=\"{name}\"")), "{name}: {html}");
    }
    assert_eq!(filtered(Some("Nepal")), filtered(None));
}

#[test]
#[should_panic(expected = "group_filter")]
fn the_group_filter_rejects_tabs_kept_in_the_address() {
    let _ = languages()
        .group_filter("All")
        .persist_tab()
        .render_to_string();
}

#[test]
fn localized_tabs_pass_groups_through_and_submit_the_filtered_out_locales() {
    let tabs = LocalizedTabs::field(
        "title",
        [
            LocalizedLocale::new("hi", "Hindi").group("India"),
            LocalizedLocale::new("ur", "Urdu").group("Pakistan"),
        ],
        |path, _| TextInput::make(path),
    )
    .group_filter("All")
    .active_group(Some("Pakistan".to_owned()));
    let state = json!({"title": {"hi": "a", "ur": "b"}});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);
    let html = crate::sdui::render_to_string(|sink| tabs.render_with_context(&ctx, sink));
    assert!(
        html.contains("kxedTabGroups({active:1,group:1,own:1})"),
        "{html}"
    );
    assert!(tag(&html, "id=\"title_locales-panel-1\"").contains("dir=\"rtl\""));
    let schema = Schema::new().component(tabs);
    assert_eq!(Dehydrator::from_schema(schema).apply(&state), state);
}
