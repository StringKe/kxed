//! 富文本字段的 DOM 合同：值载体、工具栏、面板、锁定与资产。下拉与表格面板在 `controls`，校验与脱水在 `validation`。

mod controls;
mod validation;

use super::{RichText, RichTextTool};
use crate::sdui::rich_text::RichTextRules;
use crate::sdui::{
    AsField, ClosureCtx, RenderOperation, Schema, SchemaComponentExt, Validator, ViewAsset, Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn doc(content: Value) -> Value {
    json!({"type": "doc", "content": content})
}

fn text(text: &str) -> Value {
    doc(json!([{"type": "paragraph", "content": [{"type": "text", "text": text}]}]))
}

fn linked(attrs: Value) -> Value {
    let marks = json!([{"type": "link", "attrs": attrs}]);
    doc(json!([{"type": "paragraph", "content": [{"type": "text", "text": "x", "marks": marks}]}]))
}

fn picture(token: &str) -> Value {
    let attrs = json!({"token": token, "alt": "", "width": 1, "height": 1});
    doc(json!([{"type": "image", "attrs": attrs}]))
}

fn pages() -> Vec<(String, String)> {
    vec![("game:1".to_string(), "One".to_string())]
}

fn render(field: RichText, state: Value) -> String {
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

/// 工具栏按钮的开始标签，按渲染顺序。
fn tool_buttons(html: &str) -> Vec<&str> {
    html.split("<button")
        .skip(1)
        .map(|rest| rest.split('>').next().unwrap_or(rest))
        .filter(|tag| tag.contains("data-kxed-richtext-tool="))
        .collect()
}

fn tools(html: &str) -> Vec<String> {
    tool_buttons(html)
        .into_iter()
        .filter_map(|tag| attribute(tag, "data-kxed-richtext-tool"))
        .collect()
}

fn pictured() -> RichText {
    RichText::make("body")
        .toolbar(&[RichTextTool::Bold, RichTextTool::Image])
        .image_url("/media/{token}")
}

#[test]
fn the_value_carrier_holds_the_document_as_escaped_json() {
    let value = text("<img src=x onerror=\"alert('1')\"> & more");
    let html = render(RichText::make("body").value(value.clone()), json!({}));
    assert!(!html.contains("<img"), "{html}");
    assert_eq!(json_attribute(&html, "value"), value);
    assert!(html.contains("data-livecell-value=\"json\""), "{html}");
}

#[test]
fn a_missing_or_blank_document_leaves_the_carrier_empty() {
    let blank = doc(json!([{"type": "paragraph"}]));
    for state in [json!({}), json!({"body": null}), json!({ "body": blank })] {
        let html = render(RichText::make("body"), state);
        assert_eq!(attribute(&html, "value").as_deref(), Some(""), "{html}");
    }
    let cleared = render(
        RichText::make("body").value(text("declared")),
        json!({"body": null}),
    );
    assert_eq!(attribute(&cleared, "value").as_deref(), Some(""));
}

#[test]
fn the_toolbar_follows_the_declared_tools_and_groups_neighbours() {
    let html = render(
        RichText::make("body").toolbar(&[
            RichTextTool::Heading2,
            RichTextTool::Bold,
            RichTextTool::Italic,
            RichTextTool::Undo,
        ]),
        json!({}),
    );
    assert_eq!(tools(&html), ["block", "bold", "italic", "undo"]);
    let position = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle}"));
    let order = [
        position("data-kxed-richtext-group=\"heading-tools\""),
        position("data-kxed-richtext-group=\"text-tools\""),
        position("class=\"kxed-rich-text-spacer\""),
        position("data-kxed-richtext-group=\"history-tools\""),
    ];
    assert!(order.is_sorted(), "{html}");
    assert_eq!(html.matches("data-kxed-richtext-group=").count(), 3);

    let tags = tool_buttons(&html);
    let stops: Vec<_> = tags
        .iter()
        .filter_map(|tag| attribute(tag, "tabindex"))
        .collect();
    assert_eq!(stops, ["0", "-1", "-1", "-1"]);
    assert!(tags[1].contains("x-bind:aria-pressed=\"active.bold\""));
    assert_eq!(attribute(tags[1], "aria-label").as_deref(), Some("Bold"));
    assert!(!tags[3].contains("aria-pressed"), "{}", tags[3]);
    assert!(!html.contains("x-ref=\"linkUrl\""), "{html}");
}

#[test]
fn an_empty_tool_list_renders_no_toolbar() {
    let html = render(RichText::make("body").toolbar(&[]), json!({}));
    assert!(!html.contains("role=\"toolbar\""), "{html}");
    assert!(html.contains("x-ref=\"mount\""), "{html}");
}

#[test]
fn the_image_tool_waits_for_a_usable_address_template() {
    let declared = || RichText::make("body").toolbar(&[RichTextTool::Image]);
    for field in [
        declared(),
        declared().image_url("/media/static.png"),
        declared().image_url("/{token}/{token}"),
        declared().image_url("javascript:{token}"),
        RichText::make("body").image_url("/media/{token}"),
    ] {
        let html = render(field, json!({}));
        assert!(!tools(&html).contains(&"image".to_string()), "{html}");
        assert!(!html.contains("type=\"file\""), "{html}");
        assert!(!html.contains("x-ref=\"imageAlt\""), "{html}");
        let config = json_attribute(&html, "data-kxed-richtext");
        assert!(config.get("imageUrl").is_none(), "{config}");
    }

    let html = render(
        pictured()
            .image_accept(&["image/png", "image/webp"])
            .image_max_size_bytes(2048usize),
        json!({}),
    );
    assert_eq!(tools(&html), ["bold", "image"]);
    let config = json_attribute(&html, "data-kxed-richtext");
    assert_eq!(config["imageUrl"], "/media/{token}");
    assert_eq!(config["accept"], "image/png,image/webp");
    assert_eq!(config["maxBytes"], 2048);
    assert!(html.contains("accept=\"image/png,image/webp\""), "{html}");
    assert!(html.contains("x-ref=\"imageAlt\""), "{html}");
}

#[test]
fn the_editor_config_carries_the_rules_the_server_validates_with() {
    let html = render(
        RichText::make("body")
            .toolbar(&[RichTextTool::Link])
            .link_protocols(&["HTTPS"])
            .class("wide"),
        json!({}),
    );
    let config = json_attribute(&html, "data-kxed-richtext");
    assert_eq!(config["name"], "body");
    assert_eq!(config["target"], "field:body");
    assert_eq!(config["tools"], json!(["link"]));
    assert_eq!(config["protocols"], json!(["https"]));
    assert_eq!(config["maxDepth"], json!(RichTextRules::MAX_DEPTH));
    assert_eq!(config["class"], "kxed-input kxed-rich-text wide");
}

#[test]
fn the_link_panel_offers_targets_only_when_they_are_declared() {
    let plain = render(RichText::make("body"), json!({}));
    assert!(plain.contains("x-ref=\"linkUrl\""), "{plain}");
    assert!(!plain.contains("x-ref=\"linkTarget\""), "{plain}");

    let html = render(
        RichText::make("body")
            .link_label("插入链接")
            .unlink_label("移除链接")
            .url_label("链接地址")
            .url_placeholder("https://example.com")
            .link_targets("站内页面", pages()),
        json!({}),
    );
    let (_, panel) = html.split_once("<select").expect("target select");
    assert_eq!(attribute(panel, "aria-label").as_deref(), Some("站内页面"));
    assert!(panel.contains("value=\"game:1\""), "{panel}");
    for text in ["插入链接", "移除链接", "链接地址", "https://example.com"] {
        assert!(panel.contains(text), "{text}: {panel}");
    }
}

#[test]
fn a_locked_field_disables_every_tool_and_takes_no_files() {
    for (field, lock) in [
        (pictured().disabled(), "disabled"),
        (pictured().readonly(), "readonly"),
    ] {
        let html = render(field, json!({}));
        assert_eq!(
            attribute(&html, "data-kxed-richtext-locked").as_deref(),
            Some(lock)
        );
        let tags = tool_buttons(&html);
        assert_eq!(tags.len(), 2);
        assert!(tags.iter().all(|tag| tag.contains(" disabled")), "{tags:?}");
        assert!(!html.contains("type=\"file\""), "{html}");
        // 浏览器靠载体上的同名属性决定收不收这个字段的值。
        let (_, carrier) = html.split_once("id=\"body-value\"").expect("the carrier");
        let (carrier, _) = carrier.split_once('>').expect("the carrier tag ends");
        assert!(carrier.contains(&format!(" {lock}")), "{carrier}");
        assert!(!html.contains("clearContent()"), "{html}");
    }
    let open = render(pictured(), json!({}));
    let locked = tool_buttons(&open)
        .iter()
        .any(|tag| tag.contains(" disabled"));
    assert!(!locked, "{open}");
    assert!(!open.contains("data-kxed-richtext-locked"), "{open}");
    assert!(open.contains("type=\"file\""), "{open}");
}

#[test]
fn an_editable_field_offers_to_clear_content_it_cannot_load() {
    let html = render(RichText::make("body"), json!({}));
    let (_, below) = html.split_once("x-ref=\"status\"").expect("status row");
    let (_, button) = below.split_once("<button").expect("clear button");
    let (tag, label) = button.split_once('>').expect("the button tag ends");
    for wire in [
        "x-show=\"unsupported\"",
        "x-cloak",
        "x-on:click=\"clearContent()\"",
        "type=\"button\"",
    ] {
        assert!(tag.contains(wire), "{wire}: {tag}");
    }
    assert!(label.contains("Clear content"), "{label}");
}

#[test]
fn panel_keys_hand_the_event_to_the_component() {
    let html = render(
        pictured().toolbar(&[RichTextTool::Link, RichTextTool::Image]),
        json!({}),
    );
    // 组字判断在组件里做，所以回车不能由 Alpine 的 .prevent 先拦下，三个键都要把事件传进去。
    for (wire, count) in [
        ("x-on:keydown.enter=\"applyLink($event)\"", 1),
        ("x-on:keydown.enter=\"applyAlt($event)\"", 1),
        ("x-on:keydown.escape.stop=\"closePanel($event)\"", 2),
    ] {
        assert_eq!(html.matches(wire).count(), count, "{wire}\n{html}");
    }
}

#[test]
fn autofocus_marks_the_editor_root_and_stays_out_of_the_config() {
    let html = render(RichText::make("body").autofocus(), json!({}));
    let position = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle}"));
    let order = [
        position("x-ref=\"root\""),
        position("data-kxed-richtext-autofocus"),
        position("id=\"body-value\""),
    ];
    assert!(order.is_sorted(), "{html}");
    assert!(!html.contains(" autofocus"), "{html}");
    let plain = render(RichText::make("body"), json!({}));
    assert_eq!(
        json_attribute(&html, "data-kxed-richtext"),
        json_attribute(&plain, "data-kxed-richtext")
    );
    assert!(!plain.contains("data-kxed-richtext-autofocus"), "{plain}");
}

#[test]
fn wire_attributes_stay_on_the_carrier_and_aria_goes_to_the_editor() {
    let html = render(
        RichText::make("body").live().required().error("Nope"),
        json!({}),
    );
    let mount = html.find("x-ref=\"mount\"").expect("mount element");
    for wire in [
        "data-livecell-model=\"field:body\"",
        "data-livecell-restore=\"field:body\"",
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
fn the_field_loads_its_styles_and_editor_script() {
    let (_, assets) = RichText::make("body").render_schema_with_assets(&ClosureCtx::empty());
    for file in [
        "/richtext.css",
        "/richtext-body.css",
        "/overlay.css",
        "/menu.css",
        "/kxed-richtext.js",
    ] {
        let loaded = assets.iter().any(|asset| match asset {
            ViewAsset::StyleSheet { href, .. } => href.ends_with(file),
            ViewAsset::Script { src, .. } => src.ends_with(file),
            _ => false,
        });
        assert!(loaded, "{file}: {assets:?}");
    }
}
