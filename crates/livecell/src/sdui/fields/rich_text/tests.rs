//! 富文本字段的 DOM 合同：值载体、编辑器配置、锁定、长度校验与资产。

use super::{RichText, RichTextTool};
use crate::sdui::layouts::LocalizedTabs;
use crate::sdui::rich_text::{RichTextDefaults, RichTextPreset, Settings, enter_page};
use crate::sdui::schema::SchemaComponent;
use crate::sdui::{
    AsField, ClosureCtx, ComponentEvent, EventCtx, LiveComponent, LiveResult, RenderCtx,
    RenderOperation, RenderSsr, SchemaComponentExt, SchemaRender, ViewAsset, Viewer,
};
use crate::{
    ClientKind, ClientMessage, ComponentCall, LivecellRuntime, PROTOCOL_VERSION, RuntimeError,
    UploadCredentials,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

fn render(field: impl SchemaComponent, state: Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, true);
    let html = field.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

/// 第一个名为 `name` 的属性，值已反转义。
fn attribute(html: &str, name: &str) -> Option<String> {
    let (_, rest) = html.split_once(&format!(" {name}=\""))?;
    let (raw, _) = rest.split_once('"')?;
    Some(
        raw.replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

fn json_attribute(html: &str, name: &str) -> Value {
    let raw = attribute(html, name).unwrap_or_else(|| panic!("missing {name}: {html}"));
    serde_json::from_str(&raw).expect("the attribute is JSON")
}

fn config(html: &str) -> Value {
    json_attribute(html, "data-kxed-richtext")
}

#[test]
fn the_value_carrier_holds_the_html_byte_for_byte() {
    let value = "<!-- a -->\n<script>x('1')</script><img src=\"media:a/b.png\"> &amp; <P>";
    let html = render(RichText::make("body").value(value), json!({}));
    assert!(!html.contains("<script>"), "{html}");
    assert_eq!(attribute(&html, "value").as_deref(), Some(value));
    assert!(!html.contains("data-livecell-value"), "{html}");
    assert_eq!(
        attribute(&html, "data-livecell-parts").as_deref(),
        Some("524288")
    );

    let cleared = render(RichText::make("body").value(value), json!({"body": ""}));
    assert_eq!(attribute(&cleared, "value").as_deref(), Some(""));
}

#[test]
fn field_options_sit_on_top_of_the_application_defaults() {
    let _page = enter_page(Arc::new(Settings {
        defaults: RichTextDefaults {
            preset: RichTextPreset::JoditDefault,
            options: json!({"toolbar": {"a": 1, "b": 1}, "buttons": ["bold", "italic"]}),
            ..RichTextDefaults::default()
        },
        endpoint: Some("/live".to_string()),
    }));
    let plain = config(&render(RichText::make("body"), json!({})));
    assert_eq!(plain["preset"], "jodit");
    assert_eq!(plain["tools"], Value::Null);
    assert_eq!(plain["options"]["buttons"], json!(["bold", "italic"]));
    let script = plain["edition"]["script"].as_str().unwrap();
    assert!(script.starts_with("/live/assets/"), "{script}");
    assert!(script.ends_with("/jodit.min.js"), "{script}");

    let own = config(&render(
        RichText::make("body")
            .preset(RichTextPreset::PreserveHtml)
            .options(json!({"toolbar": {"b": 2}, "buttons": ["link"], "height": 300}))
            .toolbar(&[RichTextTool::Heading2, RichTextTool::Link]),
        json!({}),
    ));
    assert_eq!(own["preset"], "preserve");
    assert_eq!(own["tools"], json!(["heading2", "link"]));
    assert_eq!(
        own["options"],
        json!({"toolbar": {"a": 1, "b": 2}, "buttons": ["link"], "height": 300})
    );
}

#[test]
fn image_settings_need_a_usable_address_template() {
    for field in [
        RichText::make("body"),
        RichText::make("body").image_url("/media/static.png"),
        RichText::make("body").image_url("/{token}/{token}"),
        RichText::make("body").image_url("javascript:{token}"),
    ] {
        let config = config(&render(field, json!({})));
        assert!(config.get("imageUrl").is_none(), "{config}");
    }
    let config = config(&render(
        RichText::make("body")
            .image_url("/media/{token}")
            .image_accept(&["image/png", "image/webp"])
            .image_max_size_bytes(2048usize)
            .import_images(),
        json!({}),
    ));
    assert_eq!(config["imageUrl"], "/media/{token}");
    assert_eq!(config["accept"], "image/png,image/webp");
    assert_eq!(config["imageMaxBytes"], 2048);
    assert_eq!(config["importImages"], true);
}

#[test]
fn the_config_carries_content_css_link_targets_and_fillable_text() {
    let config = config(&render(
        RichText::make("body")
            .content_css("p { margin: 0 }")
            .max_bytes(usize::MAX)
            .link_targets("Page", vec![("3".to_string(), "Three".to_string())])
            .link_target_attribute("data-page"),
        json!({}),
    ));
    assert_eq!(config["target"], "field:body");
    assert_eq!(config["contentCss"], "p { margin: 0 }");
    assert_eq!(config["maxBytes"], RichText::MAX_BYTES);
    assert_eq!(
        config["linkTargets"],
        json!({"label": "Page", "attribute": "data-page", "options": [["3", "Three"]]})
    );
    // 浏览器按 `{line}` 与 `{count}` 查找替换，格式化时不能丢掉或加上隔离符。
    assert_eq!(config["text"]["line"], "Line {line}");
    assert_eq!(config["text"]["characters"], "{count} characters");
    assert!(config["text"]["sourceKeys"].is_string());
    assert!(config["text"]["imageAlt"].is_string());
    for (name, text) in config["text"].as_object().unwrap() {
        let text = text.as_str().unwrap();
        assert!(
            !text.is_empty() && !text.starts_with("sdui-"),
            "{name}: {text}"
        );
    }
}

#[test]
fn the_editing_language_follows_the_localized_tab() {
    let html = render(
        LocalizedTabs::field("body", ["en", "ur"], |path, _| RichText::make(path)),
        json!({}),
    );
    let languages: Vec<(Value, Value)> = html
        .match_indices(" data-kxed-richtext=\"")
        .map(|(start, _)| {
            let config = config(&html[start..]);
            (config["lang"].clone(), config["dir"].clone())
        })
        .collect();
    assert_eq!(
        languages,
        [(json!("en"), json!("ltr")), (json!("ur"), json!("rtl"))]
    );
    // 只有正文按乌尔都语排版，页签面板与编辑器界面跟随后台语言。
    assert!(!html.contains(" dir=\"rtl\""), "{html}");
}

#[test]
fn a_locked_field_marks_the_editor_and_its_carrier() {
    for (field, lock) in [
        (RichText::make("body").disabled(), "disabled"),
        (RichText::make("body").readonly(), "readonly"),
    ] {
        let html = render(field, json!({}));
        assert_eq!(
            attribute(&html, "data-kxed-richtext-locked").as_deref(),
            Some(lock)
        );
        // 浏览器靠载体上的同名属性决定收不收这个字段的值。
        let (_, carrier) = html.split_once("id=\"body-value\"").expect("the carrier");
        let (carrier, _) = carrier.split_once('>').expect("the carrier tag ends");
        assert!(carrier.contains(&format!(" {lock}")), "{carrier}");
    }
    let open = render(RichText::make("body"), json!({}));
    assert!(!open.contains("data-kxed-richtext-locked"), "{open}");
}

#[test]
fn state_that_changes_between_renders_stays_out_of_the_config() {
    let plain = render(RichText::make("body"), json!({}));
    let html = render(
        RichText::make("body")
            .live()
            .required()
            .autofocus()
            .error("Nope"),
        json!({"body": "<p>x</p>"}),
    );
    assert_eq!(config(&html), config(&plain));
    assert!(html.contains("data-kxed-richtext-autofocus"), "{html}");
    let mount = html.find("x-ref=\"mount\"").expect("mount element");
    for wire in [
        "data-livecell-model=\"field:body\"",
        "x-on:input=\"adopt()\"",
    ] {
        assert_eq!(html.matches(wire).count(), 1, "{wire}\n{html}");
        assert!(html.find(wire) < Some(mount), "{wire}\n{html}");
    }
    let aria = json_attribute(&html, "data-kxed-richtext-attrs");
    assert_eq!(aria["aria-labelledby"], "body-label");
    assert_eq!(aria["aria-invalid"], "true");
    assert_eq!(aria["aria-required"], "true");
    assert_eq!(aria["aria-describedby"], "body-error");
}

#[test]
fn only_the_length_is_checked_and_locked_values_pass() {
    let errors = |field: RichText, html: &str| {
        let state = json!({ "body": html });
        let viewer = Viewer::anonymous();
        let none = BTreeMap::new();
        let ctx = ClosureCtx::for_render(&none, &state, &viewer, RenderOperation::Direct, true);
        field.as_field().validate(&ctx)
    };
    let field = || RichText::make("body").max_bytes(24);
    assert!(errors(field(), "<script>1</script><p>").is_empty());
    let long = "<p>123456789012345678</p>";
    assert_eq!(errors(field(), long).len(), 1);
    assert!(errors(field().readonly(), long).is_empty());
    assert_eq!(errors(field().required(), "").len(), 1);
}

#[test]
fn the_field_loads_its_styles_and_component_but_not_the_editor() {
    let (_, assets) = RichText::make("body").render_schema_with_assets(&ClosureCtx::empty());
    let loaded = |file: &str| {
        assets.iter().any(|asset| match asset {
            ViewAsset::StyleSheet { href, .. } => href.ends_with(file),
            ViewAsset::Script { src, .. } => src.ends_with(file),
            _ => false,
        })
    };
    for file in [
        "/richtext.css",
        "/richtext-theme.css",
        "/richtext-body.css",
        "/kxed-richtext.js",
    ] {
        assert!(loaded(file), "{file}: {assets:?}");
    }
    // Jodit 由组件按版本设置加载，页面不预先引入。
    assert!(!loaded("/jodit.min.js"), "{assets:?}");
}

struct Editors;

impl LiveComponent for Editors {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        (
            ctx.render(RichText::make("body").import_images()),
            ctx.render(RichText::make("plain")),
            ctx.render(RichText::make("off").import_images_if(false)),
            ctx.render(RichText::make("closed").import_images().disabled()),
            ctx.render(RichText::make("fixed").import_images().readonly()),
        )
    }
}

#[tokio::test]
async fn an_import_is_granted_only_to_an_editable_field_that_asks_for_it() {
    let runtime = LivecellRuntime::default();
    runtime.page("/editors", || Editors).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/editors", None, viewer.clone())
        .await
        .unwrap();
    let grant = |field: &str, revision: u64| {
        let credentials = UploadCredentials {
            page: mounted.page.clone(),
            connection: mounted.connection.clone(),
            csrf: mounted.csrf.clone(),
            revision,
            field: format!("field:{field}"),
            name: "import".to_string(),
            content_type: String::new(),
        };
        let (runtime, viewer) = (runtime.clone(), viewer.clone());
        async move {
            let ticket = runtime
                .upload_authorize_import(&credentials, &viewer, None)
                .await?;
            runtime.upload_release(ticket);
            Ok::<_, RuntimeError>(())
        }
    };
    assert_eq!(grant("body", 0).await, Ok(()));
    for field in ["plain", "off", "closed", "fixed", "absent"] {
        assert_eq!(
            grant(field, 0).await,
            Err(RuntimeError::Forbidden),
            "{field}"
        );
    }

    let event = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "rerender".to_string(),
        kind: ClientKind::Event,
        target: "save".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "save".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        last_applied_seq: None,
    };
    let revision = runtime.handle(event, &viewer).await.unwrap().revision;
    assert_eq!(revision, 1);
    assert_eq!(grant("body", revision).await, Ok(()));
}
