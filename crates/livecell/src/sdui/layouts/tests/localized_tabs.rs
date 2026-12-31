use crate::sdui::layouts::LocalizedTabs;
use crate::sdui::schema::{ClosureCtx, Condition, Schema, Validator};
use crate::sdui::{
    Color, Dehydrator, Icon, MarkdownEditor, RenderOperation, Size, Surface, TextInput, Textarea,
    Viewer,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

fn render_with(tabs: &LocalizedTabs, state: &Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, state, &viewer, RenderOperation::Direct, false);
    crate::sdui::render_to_string(|sink| tabs.render_with_context(&ctx, sink))
}

#[test]
fn builder_evaluates_with_real_closure_ctx_and_handles_dotted_locale_and_null() {
    let tabs = LocalizedTabs::make("i18n", [("zh.CN", "中文")], |locale| {
        let path = LocalizedTabs::field_path("title", locale);
        move |ctx: &ClosureCtx<'_>| {
            let prefix = ctx
                .get("prefix")
                .and_then(Value::as_str)
                .unwrap_or("default");
            Schema::new().component(TextInput::make(path.clone()).placeholder(prefix))
        }
    });
    let mut form = Map::new();
    LocalizedTabs::unpack_into(
        &mut form,
        "title",
        &json!({"zh.CN": "首页", "en.US": null}),
        &["zh.CN", "en.US"],
    );
    form.insert("prefix".to_owned(), json!("ctx-ok"));
    let html = render_with(&tabs, &Value::Object(form));
    assert!(html.contains("placeholder=\"ctx-ok\""), "{html}");
    assert!(html.contains("value=\"首页\""), "{html}");
    let unpacked =
        LocalizedTabs::unpack_object(&json!({"title": {"zh.CN": null}}), "title", &["zh.CN"]);
    assert_eq!(unpacked.get("zh.CN"), Some(&json!("")));
}

#[test]
fn only_the_typed_content_follows_the_script_direction_of_each_locale() {
    let tabs = LocalizedTabs::make("title_locales", ["en", "ur", "ar-SA", "zh.CN"], |code| {
        Schema::new()
            .component(TextInput::make(format!("title-{code}")).helper_text("Shown in lists"))
            .component(Textarea::make(format!("intro-{code}")))
            .component(MarkdownEditor::make(format!("body-{code}")))
            .component(TextInput::make(format!("link-{code}")).url())
    });
    let html = render_with(&tabs, &json!({}));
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
    let directed: Vec<_> = tags.iter().filter(|tag| tag.contains(" dir=")).collect();
    assert_eq!(directed.len(), 12, "{directed:?}");
}

#[test]
fn localized_tabs_builds_locale_tabs_and_round_trips_nested_json_objects() {
    let tabs = LocalizedTabs::field(
        "title",
        [("zh-CN", "简体中文"), ("en", "English")],
        |path, _| TextInput::make(path).live(),
    )
    .card();

    let state = json!({"title": {"zh-CN": "首页", "en": "Home"}});
    let html = render_with(&tabs, &state);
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

    let dehydrated = Dehydrator::from_schema(Schema::new().component(tabs)).apply(&state);
    assert_eq!(dehydrated, state);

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

#[test]
fn field_mode_defaults_to_compact_xs_plain_and_allows_overrides() {
    let field_tabs = LocalizedTabs::field("name", ["zh-CN", "en"], |p, _| TextInput::make(p))
        .label("Title")
        .helper_text("Per-locale title")
        .required();
    let html = render_with(&field_tabs, &json!({}));
    assert!(html.contains("kxed-tabs-compact"), "{html}");
    assert!(html.contains("data-kxed-size=\"xs\""), "{html}");
    assert!(html.contains("data-kxed-surface=\"plain\""), "{html}");
    assert!(html.contains("id=\"name_locales-label\""), "{html}");
    assert!(
        html.contains("aria-labelledby=\"name_locales-label\""),
        "{html}"
    );
    assert!(html.contains("id=\"name_locales-helper\""), "{html}");

    let overridden = LocalizedTabs::field("name", ["zh-CN", "en"], |p, _| TextInput::make(p))
        .compact_if(false)
        .contained()
        .size(Size::Sm)
        .surface(Surface::Card)
        .without_auto_hidden_labels();
    let overridden_html = render_with(&overridden, &json!({}));
    assert!(
        !overridden_html.contains("kxed-tabs-compact"),
        "{overridden_html}"
    );
    assert!(
        overridden_html.contains("kxed-tabs-contained"),
        "{overridden_html}"
    );
    assert!(
        !overridden_html.contains("data-kxed-size"),
        "{overridden_html}"
    );
    assert!(
        overridden_html.contains("data-kxed-surface=\"card\""),
        "{overridden_html}"
    );

    let multi = LocalizedTabs::make("multi", ["zh-CN", "en"], |l| {
        Schema::new().component(TextInput::make(format!("m_{l}")))
    });
    let multi_html = render_with(&multi, &json!({}));
    assert!(!multi_html.contains("kxed-tabs-compact"), "{multi_html}");
    assert!(!multi_html.contains("data-kxed-size"), "{multi_html}");
    assert!(
        multi_html.contains("data-kxed-surface=\"auto\""),
        "{multi_html}"
    );
}

#[test]
fn localized_tabs_supports_per_locale_visibility_badges_and_condition_propagation() {
    let tabs = LocalizedTabs::field("bio", ["zh-CN", "en", "ja"], |p, _| {
        TextInput::make(p).required()
    })
    .tab_visible(|locale, _| locale != "ja")
    .tab_badge(|locale, _| match locale {
        "zh-CN" => Some("2".to_owned()),
        "en" => Some(String::new()),
        _ => None,
    })
    .badge_color(Color::Info)
    .tab_badge_color(|locale, _| {
        if locale == "zh-CN" {
            Color::Warning
        } else {
            Color::Gray
        }
    })
    .visible_when(Condition::field("enabled").checked());

    let html = crate::sdui::strip_kx_anchors(&render_with(&tabs, &json!({"enabled": true})));
    assert!(!html.contains("bio.ja"), "{html}");
    assert!(
        html.contains("kxed-tab-badge kxed-color-warning\">2</span>"),
        "{html}"
    );
    assert_eq!(html.matches("kxed-tab-badge").count(), 1, "{html}");

    let hidden_state = json!({"enabled": false, "bio": {"zh-CN": "", "en": ""}});
    assert_eq!(
        Validator::from_schema(Schema::new().component(tabs))
            .run(&hidden_state)
            .len(),
        0
    );
}

#[test]
fn tab_mark_follows_the_form_state_of_each_locale_and_carries_text_for_screen_readers() {
    let tabs = LocalizedTabs::make("copy", ["en", "hi"], |locale| {
        Schema::new().component(TextInput::make(LocalizedTabs::field_path("title", locale)).live())
    })
    .tab_mark(|locale, ctx| {
        let filled = ctx
            .get("title")
            .and_then(|titles| titles.get(locale))
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty());
        filled.then_some((Icon::CheckCircle, "Complete"))
    });
    let marked = |state: Value| {
        let html = crate::sdui::strip_kx_anchors(&render_with(&tabs, &state));
        let mark = format!(
            "<span class=\"kxed-tab-mark\"><span aria-hidden=\"true\">{}</span><span class=\"kxed-sr-only\">Complete</span></span>",
            Icon::CheckCircle.to_html().0
        );
        ["en", "hi"].map(|locale| html.contains(&format!("{locale}{mark}</button>")))
    };
    assert_eq!(
        marked(json!({"title": {"en": "Home", "hi": ""}})),
        [true, false]
    );
    assert_eq!(
        marked(json!({"title": {"en": "", "hi": "होम"}})),
        [false, true]
    );
}

#[test]
fn field_mode_auto_hides_explicit_child_labels_and_can_restore_them() {
    let tabs = LocalizedTabs::field(
        "banner",
        [("zh-CN", "简体中文"), ("en", "English")],
        |path, _| TextInput::make(path).label("Banner 图片"),
    )
    .label("Banner 图片");
    let html = crate::sdui::strip_kx_anchors(&render_with(&tabs, &json!({})));

    let outer_label = "<span id=\"banner_locales-label\" class=\"kxed-label\">Banner 图片</span>";
    let outer_pos = html.find(outer_label).expect("outer Tabs label missing");
    let compact_pos = html
        .find("kxed-tabs-compact")
        .expect("compact tabs container missing");
    assert!(
        outer_pos < compact_pos,
        "outer label should render above compact tab strip: {html}"
    );

    assert!(
        html.contains(
            "<label id=\"banner.zh-CN-label\" class=\"kxed-label kxed-sr-only\" for=\"banner.zh-CN\">Banner 图片</label>"
        ),
        "{html}"
    );
    assert!(
        html.contains(
            "<label id=\"banner.en-label\" class=\"kxed-label kxed-sr-only\" for=\"banner.en\">Banner 图片</label>"
        ),
        "{html}"
    );
    assert!(
        !html.contains("<label id=\"banner.zh-CN-label\" class=\"kxed-label\""),
        "{html}"
    );
    assert!(
        !html.contains("<label id=\"banner.en-label\" class=\"kxed-label\""),
        "{html}"
    );

    let restored = LocalizedTabs::field(
        "banner",
        [("zh-CN", "简体中文"), ("en", "English")],
        |path, _| TextInput::make(path).label("Banner 图片"),
    )
    .label("Banner 图片")
    .without_auto_hidden_labels();
    let restored_html = crate::sdui::strip_kx_anchors(&render_with(&restored, &json!({})));
    assert!(
        restored_html.contains(
            "<label id=\"banner.zh-CN-label\" class=\"kxed-label\" for=\"banner.zh-CN\">Banner 图片</label>"
        ),
        "{restored_html}"
    );
    assert!(
        restored_html.contains(
            "<label id=\"banner.en-label\" class=\"kxed-label\" for=\"banner.en\">Banner 图片</label>"
        ),
        "{restored_html}"
    );
    assert!(
        !restored_html.contains("class=\"kxed-label kxed-sr-only\""),
        "{restored_html}"
    );
}

proptest::proptest! {
    #[test]
    fn unpack_pack_round_trips_arbitrary_and_dotted_locales(
        val_a in "[a-zA-Z0-9 _-]{0,20}",
        val_b in "[a-zA-Z0-9 _-]{0,20}",
        as_null in proptest::bool::ANY,
    ) {
        let locales = ["zh-CN", "en.US", "pt.BR"];
        let mut src = Map::new();
        src.insert("zh-CN".to_owned(), json!(val_a));
        src.insert("en.US".to_owned(), if as_null { Value::Null } else { json!(val_b) });
        src.insert("pt.BR".to_owned(), Value::Null);
        let record = json!({"title": src});
        let unpacked = LocalizedTabs::unpack_object(&record, "title", &locales);
        proptest::prop_assert_eq!(unpacked.get("pt.BR"), Some(&json!("")));
        let packed_obj = LocalizedTabs::pack_object(&json!({"title": unpacked}), "title", &locales);
        let mut form = Map::new();
        LocalizedTabs::unpack_into(&mut form, "title", &record["title"], &locales);
        let packed_form = LocalizedTabs::pack_object(&Value::Object(form), "title", &locales);
        proptest::prop_assert_eq!(&packed_obj, &packed_form);
        if val_a.trim().is_empty() {
            proptest::prop_assert!(!packed_obj.contains_key("zh-CN"));
        } else {
            proptest::prop_assert_eq!(packed_obj.get("zh-CN"), Some(&json!(val_a)));
        }
        if as_null || val_b.trim().is_empty() {
            proptest::prop_assert!(!packed_obj.contains_key("en.US"));
        } else {
            proptest::prop_assert_eq!(packed_obj.get("en.US"), Some(&json!(val_b)));
        }
        proptest::prop_assert!(!packed_obj.contains_key("pt.BR"));
    }
}
