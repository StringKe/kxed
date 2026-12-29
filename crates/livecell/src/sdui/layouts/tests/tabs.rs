use crate::sdui::layouts::{Tab, TabPlacement, Tabs, tab_url_key};
use crate::sdui::schema::{ClosureCtx, Condition, Validator};
use crate::sdui::{
    Color, Dehydrator, Icon, PreEscaped, RenderOperation, Schema, Size, TextInput, Viewer,
};
use serde_json::json;
use std::collections::BTreeMap;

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
    assert!(html.contains("x-data=\"kxedTabs({active: 1})\""));
    assert!(html.contains("role=\"tablist\""));
    assert!(html.contains("id=\"account_tabs-tab-1\""));
    assert!(html.contains("aria-selected=\"true\""));
    assert!(html.contains("x-on:click=\"activate(0)\""));
    assert!(html.contains("x-cloak=\"\""));
    assert!(!html.contains("data-livecell-navigate"));
    assert!(!html.starts_with("<div class=\"kxed-field\""));
    assert!(!html.contains("aria-labelledby=\"account_tabs-label\""));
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
    assert!(!html.contains("kxedTabs("));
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
    // 关闭按钮不进 Tab 顺序，但读屏必须找得到它。
    assert!(html.contains("aria-label=\"Close tab Notes\" tabindex=\"-1\" data-livecell-click"));
    // tablist 只允许页签：它单独成一个元素，经 aria-owns 领走页签，关闭按钮留在外面。
    assert_eq!(html.matches("role=\"tablist\"").count(), 1, "{html}");
    assert!(
        html.contains("<span class=\"kxed-sr-only\" role=\"tablist\" aria-owns=\"docs-tab-0 docs-tab-1 docs-tab-2\""),
        "{html}"
    );
    assert!(html.contains("data-kxed-errors-label=\"Errors\""), "{html}");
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
    assert!(!card.contains("aria-owns"));
    assert!(!card.contains("kxed-tab-add"));
    assert!(!card.contains("kxed-tab-bar"));
}

#[test]
fn tab_badge_color_and_icon_render_without_empty_badges() {
    let build = || {
        Tabs::make("alerts").tabs([
            Tab::make("Open")
                .slug("open")
                .icon(Icon::Check)
                .badge("3")
                .badge_color(Color::Warning),
            Tab::make("Empty").slug("empty").badge(""),
        ])
    };
    for raw in [
        build().render_to_string(),
        build()
            .persist_tab()
            .location("/alerts", None)
            .render_to_string(),
    ] {
        let html = crate::sdui::strip_kx_anchors(&raw);
        assert!(
            html.contains("class=\"kxed-tab-icon\" aria-hidden=\"true\""),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"kxed-tab-badge kxed-color-warning\">3</span>"),
            "{html}"
        );
        assert_eq!(html.matches("kxed-tab-badge").count(), 1, "{html}");
    }
}

#[test]
fn hidden_tabs_filter_triggers_fall_back_active_and_keep_dehydration() {
    let tabs = Tabs::make("vis").active(0).tabs([
        Tab::make("Secret")
            .slug("secret")
            .hidden()
            .schema(Schema::new().component(TextInput::make("secret_field"))),
        Tab::make("Locked").slug("locked").disabled(),
        Tab::make("Public")
            .slug("public")
            .schema(Schema::new().component(TextInput::make("public_field"))),
    ]);
    let html = tabs.render_to_string();
    assert!(!html.contains("Secret"), "{html}");
    assert!(html.contains("x-data=\"kxedTabs({active: 1})\""), "{html}");
    assert!(html.contains("id=\"vis-tab-1\""), "{html}");

    let persisted = Tabs::make("vis")
        .persist_tab()
        .location("/p", Some("vis_tab=secret"))
        .tabs([
            Tab::make("Secret").slug("secret").hidden(),
            Tab::make("Locked").slug("locked").disabled(),
            Tab::make("Public").slug("public"),
        ])
        .render_to_string();
    assert!(
        persisted.contains("id=\"vis-tab-1\" class=\"kxed-tab kxed-tab-link\" role=\"tab\" href=\"/p?vis_tab=public\" data-livecell-navigate=\"\" aria-selected=\"true\""),
        "{persisted}"
    );

    let all_hidden = Tabs::make("none")
        .tabs([Tab::make("A").hidden(), Tab::make("B").hidden_if(true)])
        .render_to_string();
    assert!(all_hidden.is_empty(), "{all_hidden}");

    // 正常提交不带隐藏页签字段；静态全量收集（collecting_hidden）仍收集隐藏面板子字段。
    let state = json!({"secret_field": "s", "public_field": "p"});
    let schema = Schema::new().component(tabs);
    let dehydrated = Dehydrator::from_schema(schema.clone()).apply(&state);
    assert_eq!(dehydrated, json!({"public_field": "p"}));
    #[cfg(feature = "fly")]
    {
        let collector = std::sync::Mutex::new(Vec::new());
        let ctx = ClosureCtx::empty();
        let all_ctx = ctx.collecting_all_into(&collector);
        let _ = crate::sdui::render_to_string(|sink| schema.render(&all_ctx, sink));
        let names: Vec<String> = collector
            .into_inner()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert!(names.contains(&"secret_field".to_owned()), "{names:?}");
        assert!(names.contains(&"public_field".to_owned()), "{names:?}");
    }
}

#[test]
fn tabs_field_chrome_renders_in_header_tablist_panels_helper_order() {
    let html = crate::sdui::strip_kx_anchors(
        &account_tabs()
            .label("Account")
            .tooltip("Manage profile and security")
            .hint("Optional")
            .helper_text("Changes apply immediately")
            .required()
            .render_to_string(),
    );
    assert!(html.starts_with("<div class=\"kxed-field\">"), "{html}");
    for expected in [
        "id=\"account_tabs-label\" class=\"kxed-label\"",
        "class=\"kxed-required\" aria-hidden=\"true\">* </span>",
        "class=\"kxed-hint\">Optional</span>",
        "aria-labelledby=\"account_tabs-label\"",
        "id=\"account_tabs-helper\" class=\"kxed-helper\">Changes apply immediately</p>",
    ] {
        assert!(html.contains(expected), "missing {expected}: {html}");
    }
    let pos = [
        html.find("class=\"kxed-field-header\"").unwrap(),
        html.find("role=\"tablist\"").unwrap(),
        html.find("role=\"tabpanel\"").unwrap(),
        html.find("id=\"account_tabs-helper\"").unwrap(),
    ];
    assert!(pos.windows(2).all(|w| w[0] < w[1]), "{pos:?}: {html}");
}

/// 有字段头尾时条件与跨列写在外壳上，收起时标题与说明一起消失；否则写在页签容器自己身上。
#[test]
fn the_condition_and_the_span_sit_on_the_outermost_element() {
    let build = || {
        account_tabs()
            .column_span(2)
            .visible_when(Condition::field("mode").eq("custom"))
    };
    for (tabs, root, scope) in [
        (build(), "kxed-tabs", "kxedTabs({active: 0})"),
        (build().persist_tab(), "kxed-tabs", "{}"),
        (build().label("Account"), "kxed-field", "{}"),
    ] {
        let html = tabs.render_to_string();
        let start = &html[..html.find('>').unwrap()];
        for expected in [
            format!("class=\"{root}\""),
            format!("x-data=\"{scope}\""),
            "data-kxed-when=".to_owned(),
            "x-show=\"$when\"".to_owned(),
            "display:none".to_owned(),
        ] {
            assert!(start.contains(&expected), "missing {expected}: {start}");
        }
        assert_eq!(html.matches("data-kxed-when=").count(), 1, "{html}");
    }
}

#[test]
fn tabs_visible_when_propagates_to_validation_and_dehydration() {
    let build = || {
        Schema::new().component(
            Tabs::make("cond")
                .visible_when(Condition::field("mode").eq("custom"))
                .tabs([Tab::make("One").schema(
                    Schema::new()
                        .component(TextInput::make("title").required())
                        .component(TextInput::make("kept").saved(true)),
                )]),
        )
    };
    let hidden_state = json!({"mode": "auto", "title": "", "kept": "keep"});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &hidden_state,
        &viewer,
        RenderOperation::Direct,
        false,
    );
    let html = crate::sdui::render_to_string(|s| build().render(&ctx, s));
    assert!(html.contains("x-show="), "{html}");
    assert!(html.contains("display:none"), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);

    assert_eq!(Validator::from_schema(build()).run(&hidden_state).len(), 0);
    let dehydrated = Dehydrator::from_schema(build()).apply(&hidden_state);
    assert_eq!(dehydrated, json!({"kept": "keep"}));

    let shown_state = json!({"mode": "custom", "title": "", "kept": "keep"});
    assert_eq!(Validator::from_schema(build()).run(&shown_state).len(), 1);
}
