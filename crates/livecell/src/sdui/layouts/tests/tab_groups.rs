use super::render_ctx;
use crate::sdui::layouts::{LocalizedLocale, LocalizedTabs, Tab, Tabs};
use crate::sdui::schema::{ClosureCtx, SchemaComponent, SchemaComponentExt};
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

/// 属性里的单引号会被转义，还原后才好和 Alpine 表达式比对。
fn html(component: &impl SchemaComponent) -> String {
    component
        .render_schema_to_string(&ClosureCtx::empty())
        .replace("&#39;", "'")
}

/// 从 `needle` 所在位置取出整个起始标签。
fn tag<'a>(html: &'a str, needle: &str) -> &'a str {
    let at = html
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle}: {html}"));
    let start = html[..at].rfind('<').unwrap();
    &html[start..at + html[at..].find('>').unwrap()]
}

fn frames(html: &str) -> Vec<&str> {
    html.match_indices("class=\"kxed-tab-group\"")
        .map(|(at, _)| &html[at..at + html[at..].find('>').unwrap()])
        .collect()
}

#[test]
fn adjacent_tabs_of_one_group_share_a_frame_and_describe_each_tab() {
    let page = html(&languages());
    let shown = frames(&page);
    assert_eq!(shown.len(), 2, "{page}");
    assert!(shown[0].contains("data-kxed-tone=\"0\""), "{page}");
    assert!(shown[1].contains("data-kxed-tone=\"1\""), "{page}");
    for index in [1, 2] {
        assert!(
            tag(&page, &format!("id=\"lang-tab-{index}\""))
                .contains("aria-describedby=\"lang-group-1\""),
            "{page}"
        );
    }
    assert!(tag(&page, "id=\"lang-tab-4\"").contains("aria-describedby=\"lang-group-3\""));
    assert!(!tag(&page, "id=\"lang-tab-0\"").contains("aria-describedby"));
    assert!(page.contains("x-data=\"kxedTabs({active: 0})\""), "{page}");
}

#[test]
fn group_names_show_by_default_and_stay_readable_to_assistive_tech_when_turned_off() {
    let labelled = html(&languages());
    assert!(!tag(&labelled, "id=\"lang-group-1\"").contains(" hidden"));
    let quiet = html(&languages().without_group_labels());
    assert!(tag(&quiet, "id=\"lang-group-1\"").contains(" hidden"));
    assert!(quiet.contains("India"), "{quiet}");
    assert!(tag(&quiet, "id=\"lang-tab-1\"").contains("aria-describedby=\"lang-group-1\""));
}

#[test]
fn an_empty_group_name_renders_like_no_group() {
    let plain = Tabs::make("t").tabs([Tab::make("A"), Tab::make("B")]);
    let empty = Tabs::make("t").tabs([Tab::make("A").group(""), Tab::make("B").group("")]);
    assert_eq!(html(&empty), html(&plain));
}

#[test]
fn the_filter_row_is_a_plain_tab_strip_that_lists_every_group_once() {
    let (row, tabs) = Tabs::make("split")
        .tabs([
            Tab::make("A").group("G"),
            Tab::make("B"),
            Tab::make("C").group("G"),
        ])
        .with_group_filter("All");
    let row = html(&row);
    crate::sdui::csp_subset::assert_csp_subset(&row);
    assert_eq!(row.matches("role=\"tab\"").count(), 2, "{row}");
    assert!(row.contains("x-data=\"kxedTabGroups({tabs:'split',group:-1})\""));
    assert!(row.contains("aria-controls=\"split-panel-0 split-panel-2\""));
    assert!(tag(&row, "pick(-1)").contains("aria-selected=\"true\""));
    assert!(tag(&row, "pick(0)").contains("aria-selected=\"false\""));
    assert_eq!(frames(&html(&tabs)).len(), 2);
}

#[test]
fn a_filtered_strip_starts_on_all_tabs_and_knows_where_each_group_lands() {
    let (_, tabs) = languages().with_group_filter("All");
    let page = html(&tabs);
    crate::sdui::csp_subset::assert_csp_subset(&page);
    // 巴基斯坦组的第一个页签被禁用，切组改选下一个可用的。
    assert!(
        page.contains("kxedTabGroups({tabs:'lang',active:0,group:-1,own:-1,first:[1, 4]})"),
        "{page}"
    );
    assert!(page.contains("x-on:click=\"select(2, 0)\""), "{page}");
    assert!(!tag(&page, "id=\"lang-tab-0\"").contains(" hidden"));
    assert!(frames(&page).iter().all(|frame| !frame.contains(" hidden")));
}

#[test]
fn the_initial_group_hides_other_tabs_and_moves_the_selection_into_it() {
    let filtered = |group: Option<&str>, active: usize| {
        let (row, tabs) = languages()
            .active(active)
            .active_group(group.map(str::to_owned))
            .with_group_filter("All");
        (html(&row), html(&tabs))
    };
    let (row, page) = filtered(Some("Pakistan"), 0);
    assert!(tag(&row, "pick(1)").contains("aria-selected=\"true\""));
    assert!(page.contains("active:4,group:1,own:1"), "{page}");
    assert!(tag(&page, "id=\"lang-tab-4\"").contains("aria-selected=\"true\""));
    assert!(tag(&page, "id=\"lang-tab-0\"").contains(" hidden"));
    let hidden: Vec<bool> = frames(&page)
        .iter()
        .map(|frame| frame.contains(" hidden"))
        .collect();
    assert_eq!(hidden, [true, false], "{page}");
    for name in ["base", "hi", "ta", "sd", "ur"] {
        assert!(page.contains(&format!("name=\"{name}\"")), "{name}: {page}");
    }
    // 声明的页签就在这一组里时以它为准，不退回组里第一个。
    let (_, page) = filtered(Some("India"), 2);
    assert!(page.contains("active:2,group:0,own:0"), "{page}");
    assert_eq!(filtered(Some("Nepal"), 0), filtered(None, 0));
}

#[test]
#[should_panic(expected = "with_group_filter")]
fn the_group_filter_rejects_tabs_kept_in_the_address() {
    let (_, tabs) = languages().persist_tab().with_group_filter("All");
    let _ = html(&tabs);
}

#[test]
fn localized_tabs_pass_groups_through_and_submit_the_filtered_out_locales() {
    let (row, tabs) = LocalizedTabs::field(
        "title",
        [
            LocalizedLocale::new("hi", "Hindi").group("India"),
            LocalizedLocale::new("ur", "Urdu").group("Pakistan"),
        ],
        |path, _| TextInput::make(path),
    )
    .active_group(Some("Pakistan".to_owned()))
    .with_group_filter("All");
    let row = html(&row);
    assert!(row.contains("kxedTabGroups({tabs:'title_locales',group:1})"));
    assert!(row.contains("aria-controls=\"title_locales-panel-1\""));
    let state = json!({"title": {"hi": "a", "ur": "b"}});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);
    let page = tabs.render_schema_to_string(&ctx);
    assert!(page.contains("active:1,group:1,own:1"), "{page}");
    assert!(tag(&page, "id=\"title.ur\"").contains("dir=\"rtl\""));
    let schema = Schema::new().component(tabs);
    assert_eq!(Dehydrator::from_schema(schema).apply(&state), state);
}

#[test]
fn filter_row_and_tab_strip_stay_aligned_when_tabs_are_hidden() {
    let (row, tabs) = Tabs::make("vis_groups")
        .tabs([
            Tab::make("HiddenOnly").group("Ghost").hidden(),
            Tab::make("Hindi").group("India"),
            Tab::make("Tamil").group("India").hidden(),
            Tab::make("Urdu").group("Pakistan"),
        ])
        .with_group_filter("All");
    let row_html = html(&row);
    let tabs_html = html(&tabs);
    assert!(!row_html.contains("Ghost"), "{row_html}");
    assert!(
        row_html.contains("aria-controls=\"vis_groups-panel-0\""),
        "{row_html}"
    );
    assert!(
        row_html.contains("aria-controls=\"vis_groups-panel-1\""),
        "{row_html}"
    );
    assert!(tabs_html.contains("first:[0, 1]"), "{tabs_html}");

    let (loc_row, loc_tabs) = LocalizedTabs::field(
        "note",
        [
            LocalizedLocale::new("fr", "French").group("EU"),
            LocalizedLocale::new("hi", "Hindi").group("Asia"),
        ],
        |path, _| TextInput::make(path),
    )
    .tab_visible(|code, _| code != "fr")
    .with_group_filter("All");
    let loc_row_html = html(&loc_row);
    let loc_tabs_html = html(&loc_tabs);
    assert!(!loc_row_html.contains("EU"), "{loc_row_html}");
    assert!(
        loc_row_html.contains("aria-controls=\"note_locales-panel-0\""),
        "{loc_row_html}"
    );
    assert!(loc_tabs_html.contains("first:[0]"), "{loc_tabs_html}");
}
