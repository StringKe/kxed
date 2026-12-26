use crate::sdui::layouts::LocalizedTabs;
use crate::sdui::schema::{ClosureCtx, Schema};
use crate::sdui::{RenderOperation, TextInput, Viewer};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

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
    let state = Value::Object(form);
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = crate::sdui::render_to_string(|sink| tabs.render_with_context(&ctx, sink));
    assert!(html.contains("placeholder=\"ctx-ok\""), "{html}");
    assert!(html.contains("value=\"首页\""), "{html}");
    let unpacked =
        LocalizedTabs::unpack_object(&json!({"title": {"zh.CN": null}}), "title", &["zh.CN"]);
    assert_eq!(unpacked.get("zh.CN"), Some(&json!("")));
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
