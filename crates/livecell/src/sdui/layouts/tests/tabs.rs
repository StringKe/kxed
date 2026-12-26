use crate::sdui::layouts::{Tab, TabPlacement, Tabs, tab_url_key};
use crate::sdui::{PreEscaped, Schema, Size, TextInput};

fn account_tabs() -> Tabs {
    Tabs::make("account tabs").tabs([
        Tab::make("Profile")
            .slug("profile")
            .schema(Schema::new().component(TextInput::make("name"))),
        Tab::make("Security")
            .slug("security")
            .schema(Schema::new().component(TextInput::make("password"))),
    ])
}

#[test]
fn tabs_render_accessible_alpine_local_state_without_server_binding() {
    let (_, assets) =
        crate::RenderSsrExt::render_with_assets(&Tabs::make("bare").tabs([Tab::make("A")]));
    assert!(!assets.is_empty());
    let html = account_tabs().active(1).render_to_string();
    assert!(html.contains("x-data=\"{active:1}\""));
    assert!(html.contains("role=\"tablist\""));
    assert!(html.contains("id=\"account_tabs-tab-1\""));
    assert!(html.contains("aria-selected=\"true\""));
    assert!(html.contains("x-on:click=\"active = 0\""));
    assert!(html.contains("x-cloak=\"\""));
    assert!(!html.contains("data-livecell-navigate"));
}

/// 档位只写在页签条上：面板正文里的字段不跟着变档，默认档 sm 不写属性。
#[test]
fn tab_size_marks_only_the_tablist() {
    for (size, value) in [(Size::Xs, "xs"), (Size::Md, "md"), (Size::Lg, "lg")] {
        let html = account_tabs().size(size).render_to_string();
        let attribute = format!("data-kxed-size=\"{value}\"");
        assert_eq!(html.matches(&attribute).count(), 1, "{html}");
        let at = html.find("role=\"tablist\"").unwrap();
        let start = html[..at].rfind('<').unwrap();
        let end = at + html[at..].find('>').unwrap();
        assert!(html[start..end].contains(&attribute), "{html}");
    }
    let md = account_tabs().size(Size::Sm).render_to_string();
    assert!(!md.contains("data-kxed-size"), "{md}");
}

#[test]
fn persisted_tabs_move_the_active_tab_into_a_shareable_address() {
    let html = account_tabs()
        .persist_tab()
        .location("/settings", Some("?page=2"))
        .render_to_string();
    assert!(html.contains("href=\"/settings?page=2&amp;account_tabs_tab=profile\""));
    assert!(html.contains("href=\"/settings?page=2&amp;account_tabs_tab=security\""));
    assert!(html.contains("data-livecell-navigate=\"\""));
    assert!(!html.contains("{active:"));
    assert!(!html.contains("x-show"));
    assert!(!html.contains("x-cloak"));
    assert_eq!(tab_url_key("account tabs"), "account_tabs_tab");
}

#[test]
fn persisted_tabs_read_the_active_tab_back_from_the_address() {
    let html = account_tabs()
        .persist_tab()
        .location("/settings", Some("account_tabs_tab=security"))
        .render_to_string();
    let selected = html
        .split("<a ")
        .filter(|anchor| anchor.contains("aria-selected=\"true\""))
        .count();
    assert_eq!(selected, 1);
    assert!(html.contains("id=\"account_tabs-tab-1\" class=\"kxed-tab kxed-tab-link\""));
    assert!(html.contains("id=\"account_tabs-panel-0\" class=\"kxed-tab-panel\" hidden"));
    assert!(html.contains("name=\"password\""));
}

#[test]
fn unknown_or_disabled_tabs_fall_back_without_dropping_other_query_keys() {
    let html = Tabs::make("filters")
        .persist_tab()
        .location("/inbox", Some("q=alpha&filters_tab=nope"))
        .tabs([Tab::make("All"), Tab::make("Archived").disabled()])
        .render_to_string();
    assert!(html.contains("href=\"/inbox?q=alpha&amp;filters_tab=0\""));
    assert!(html.contains("id=\"filters-tab-0\" class=\"kxed-tab kxed-tab-link\""));
    assert!(html.contains("<button id=\"filters-tab-1\" class=\"kxed-tab\""));
    assert!(html.contains(" disabled"));
}

#[test]
fn tab_lists_navigate_by_arrow_keys_along_their_orientation() {
    let top = account_tabs().render_to_string();
    assert!(top.contains("role=\"tablist\" data-livecell-tabs"), "{top}");
    assert!(!top.contains("x-on:keydown"), "{top}");
    assert!(!top.contains("aria-orientation="));
    assert!(!top.contains("kxed-tabs-start"));

    let start = account_tabs()
        .placement(TabPlacement::Start)
        .render_to_string();
    assert!(start.starts_with("<div class=\"kxed-tabs kxed-tabs-start\""));
    assert!(start.contains("aria-orientation=\"vertical\""));
    let bottom = account_tabs()
        .placement(TabPlacement::Bottom)
        .render_to_string();
    assert!(bottom.contains("kxed-tabs-bottom"));
    assert!(!bottom.contains("aria-orientation="));
    assert!(
        account_tabs()
            .placement(TabPlacement::End)
            .render_to_string()
            .contains("kxed-tabs-end")
    );
}

#[test]
fn line_tabs_end_the_tablist_with_a_hidden_ink_and_card_tabs_do_not() {
    let html = account_tabs().render_to_string();
    assert_eq!(html.matches("class=\"kxed-tab-ink\"").count(), 1, "{html}");
    let list_end = html
        .find("<div id=\"account_tabs-panel-0\"")
        .expect("first panel");
    let ink =
        html.find("<span class=\"kxed-tab-ink\" aria-hidden=\"true\"></span><!--/kx:b:2--></div>");
    assert!(ink.is_some_and(|at| at < list_end), "{html}");
    let persisted = account_tabs()
        .persist_tab()
        .placement(TabPlacement::Start)
        .render_to_string();
    assert_eq!(persisted.matches("kxed-tab-ink").count(), 1);
    assert!(
        !account_tabs()
            .card()
            .render_to_string()
            .contains("kxed-tab-ink")
    );
}

#[test]
fn persisted_panels_rely_on_the_hidden_attribute_and_local_panels_on_x_show() {
    let persisted = account_tabs()
        .persist_tab()
        .location("/settings", None)
        .render_to_string();
    assert_eq!(
        persisted.matches("class=\"kxed-tab-panel\" hidden").count(),
        1
    );
    let local = account_tabs().render_to_string();
    assert_eq!(local.matches("x-show=\"active === ").count(), 2);
}

#[test]
fn card_tabs_and_the_extra_area_sit_outside_the_tablist() {
    let html = account_tabs()
        .card()
        .extra(PreEscaped("Help".to_owned()))
        .render_to_string();
    assert!(html.starts_with("<div class=\"kxed-tabs kxed-tabs-card\""));
    assert!(html.contains("<div class=\"kxed-tab-bar\"><!--kx:t--><div class=\"kxed-tab-list\""));
    assert!(html.contains(
        "</div><!--/kx:t--><!--kx:b:1--><!--/kx:b:1--><!--kx:b:2--><div class=\"kxed-tab-extra\"><!--kx:t-->Help<!--/kx:t--></div><!--/kx:b:2--></div>"
    ));
    assert!(!html.contains("kxed-tab-close"));
    assert!(!html.contains("kxed-tabs-editable"));
}

#[test]
fn editable_cards_send_close_and_add_actions_with_the_tab_slug() {
    let tabs = Tabs::make("docs")
        .editable_card("close_doc")
        .add_action("add_doc")
        .close_label("Close tab")
        .tabs([
            Tab::make("Readme").slug("readme").without_close_button(),
            Tab::make("Notes").slug("notes"),
            Tab::make("Locked").slug("locked").disabled(),
        ]);
    let html = tabs.render_to_string();

    assert!(html.starts_with("<div class=\"kxed-tabs kxed-tabs-card kxed-tabs-editable\""));
    assert_eq!(
        html.matches("class=\"kxed-close-button kxed-tab-close\"")
            .count(),
        1
    );
    assert!(html.contains(
        "<span class=\"kxed-tab-item\" role=\"presentation\"><!--kx:t--><button id=\"docs-tab-1\""
    ));
    assert!(html.contains("aria-label=\"Close tab Notes\" tabindex=\"-1\" aria-hidden=\"true\""));
    assert!(html.contains(
        "data-livecell-click=\"close_doc\" data-livecell-params=\"[&quot;notes&quot;]\""
    ));
    assert!(html.contains("aria-keyshortcuts=\"Delete\""));
    assert!(!html.contains("x-on:keydown"), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("class=\"kxed-tab-add\" aria-label=\"Add tab\" data-livecell-click=\"add_doc\" type=\"button\""));

    let card = Tabs::make("docs")
        .card()
        .add_action("add_doc")
        .tabs([Tab::make("A")])
        .render_to_string();
    assert!(!card.contains("kxed-tab-add"));
    assert!(!card.contains("kxed-tab-bar"));
}

#[test]
fn only_the_typed_content_follows_the_script_direction_of_each_locale() {
    use crate::sdui::{
        ClosureCtx, LocalizedTabs, MarkdownEditor, RenderOperation, Schema, TextInput, Textarea,
        Viewer,
    };
    use std::collections::BTreeMap;

    let tabs = LocalizedTabs::make("title_locales", ["en", "ur", "ar-SA", "zh.CN"], |code| {
        Schema::new()
            .component(TextInput::make(format!("title-{code}")).helper_text("Shown in lists"))
            .component(Textarea::make(format!("intro-{code}")))
            .component(MarkdownEditor::make(format!("body-{code}")))
            .component(TextInput::make(format!("link-{code}")).url())
    });
    let state = serde_json::json!({});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = crate::sdui::render_to_string(|sink| tabs.render_with_context(&ctx, sink));
    let tags: Vec<&str> = html
        .split('<')
        .filter_map(|tag| tag.split_once('>'))
        .map(|(tag, _)| tag)
        .collect();
    for (code, dir) in [("en", "ltr"), ("ur", "rtl"), ("ar-SA", "rtl")] {
        let expected = format!("lang=\"{code}\" dir=\"{dir}\"");
        for name in ["title", "intro", "body"] {
            let control = format!(" id=\"{name}-{code}\"");
            let tag = tags.iter().find(|tag| tag.contains(&control)).unwrap();
            assert!(tag.contains(&expected), "{tag}");
        }
    }
    // 每种语言只有三个输入框和 Markdown 预览带方向，面板、标签、说明与网址输入框都不带。
    let directed: Vec<_> = tags.iter().filter(|tag| tag.contains(" dir=")).collect();
    assert_eq!(directed.len(), 12, "{directed:?}");
}

#[test]
fn localized_tabs_builds_locale_tabs_and_round_trips_nested_json_objects() {
    use crate::sdui::{
        ClosureCtx, Dehydrator, LocalizedTabs, RenderOperation, Schema, TextInput, Viewer,
    };
    use serde_json::{Map, json};
    use std::collections::BTreeMap;

    let tabs = LocalizedTabs::field(
        "title",
        [("zh-CN", "简体中文"), ("en", "English")],
        |path, _| TextInput::make(path).live(),
    )
    .card();

    let state = json!({"title": {"zh-CN": "首页", "en": "Home"}});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = crate::sdui::render_to_string(|sink| tabs.render_with_context(&ctx, sink));

    assert!(html.contains("简体中文"), "{html}");
    assert!(html.contains("English"), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:title.zh-CN\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-model=\"field:title.en\""),
        "{html}"
    );
    assert!(html.contains("value=\"首页\""), "{html}");
    assert!(html.contains("value=\"Home\""), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);

    let schema = Schema::new().component(tabs);
    let dehydrated = Dehydrator::from_schema(schema).apply(&state);
    assert_eq!(
        dehydrated,
        json!({"title": {"zh-CN": "首页", "en": "Home"}})
    );

    // JSON 字符串拆装与打包回写，忽略纯空白项。
    let raw_record = json!({"title": "{\"zh-CN\":\"标题\"}"});
    let unpacked = LocalizedTabs::unpack_object(&raw_record, "title", &["zh-CN", "en"]);
    assert_eq!(unpacked.get("zh-CN"), Some(&json!("标题")));
    assert_eq!(unpacked.get("en"), Some(&json!("")));

    let mut form_state = Map::new();
    LocalizedTabs::unpack_into(
        &mut form_state,
        "title",
        &raw_record["title"],
        &["zh-CN", "en"],
    );
    assert_eq!(form_state["title"], json!({"zh-CN": "标题", "en": ""}));

    let packed = LocalizedTabs::pack_object(
        &json!({"title": {"zh-CN": "新标题", "en": "   "}}),
        "title",
        &["zh-CN", "en"],
    );
    assert_eq!(packed.len(), 1);
    assert_eq!(packed.get("zh-CN"), Some(&json!("新标题")));
}

#[test]
fn localized_form_inputs_preserve_dotted_locale_keys_and_normalize_null() {
    use crate::sdui::LocalizedTabs;
    use serde_json::json;
    for locale in ["zh.CN", "en.US", "pt.BR"] {
        let (language, region) = locale.split_once('.').unwrap();
        for value in [
            json!(null),
            json!(""),
            json!("  "),
            json!("Title"),
            json!("标题"),
        ] {
            let record = json!({"title":{(locale):value}});
            let fields = LocalizedTabs::unpack_object(&record, "title", &[locale]);
            let expected = if value.is_null() {
                json!("")
            } else {
                value.clone()
            };
            assert_eq!(fields[locale], expected);
            let nested = json!({"title":{(language):{(region):value}}});
            let flat = json!({(format!("title.{locale}")):value});
            for data in [record, nested, flat] {
                let packed = LocalizedTabs::pack_object(&data, "title", &[locale]);
                let visible = value.as_str().is_some_and(|s| !s.trim().is_empty());
                assert_eq!(packed.get(locale), visible.then_some(&value), "{data}");
            }
        }
    }
}
