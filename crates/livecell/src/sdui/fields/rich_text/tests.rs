use super::{RichText, RichTextTool};
use crate::sdui::{SchemaComponentExt, ViewAsset};

fn strip_kx_anchors(html: &str) -> String {
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("<!--") {
        no_comments.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if after.starts_with("kx:") || after.starts_with("/kx:") {
            if let Some(end) = after.find("-->") {
                rest = &after[end + 3..];
                continue;
            }
        }
        no_comments.push_str("<!--");
        rest = after;
    }
    no_comments.push_str(rest);
    let mut out = String::with_capacity(no_comments.len());
    let mut rest = no_comments.as_str();
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}

#[test]
fn renders_the_trix_dom_contract() {
    let html = strip_kx_anchors(&RichText::make("body").label("Body").render_to_string());
    assert!(html.contains("<div class=\"kxed-rich-text-editor\""));
    assert!(html.contains("data-livecell-key=\"rich-text:body\""));
    assert!(html.contains("<trix-toolbar id=\"body-toolbar\" class=\"kxed-rich-text-toolbar\">"));
    assert!(html.contains(
        "<trix-editor id=\"body\" class=\"kxed-input kxed-rich-text\" aria-labelledby=\"body-label\" data-livecell-invalid-for=\"body\" input=\"body-value\" toolbar=\"body-toolbar\"></trix-editor>"
    ));
    assert!(html.contains(
        "<input id=\"body-value\" data-livecell-bind=\"field:body\" name=\"body\" type=\"hidden\" value=\"\" x-ref=\"richTextValue\">"
    ));
    // label 的 for 指向 <trix-editor> 让点击落到编辑区；可访问名称另走 aria-labelledby。
    assert!(html.contains("<label id=\"body-label\" class=\"kxed-label\" for=\"body\">"));
}

#[test]
fn the_editor_is_named_by_a_derived_label_when_none_is_declared() {
    let html = strip_kx_anchors(&RichText::make("body").render_to_string());
    assert!(
        html.contains(
            "<label id=\"body-label\" class=\"kxed-label kxed-sr-only\" for=\"body\">Body</label>"
        ),
        "{html}"
    );
    assert!(
        html.contains("aria-labelledby=\"body-label\" data-livecell-invalid-for=\"body\" input=\"body-value\""),
        "{html}"
    );

    let unlabelled = RichText::make("body").label("").render_to_string();
    assert!(!unlabelled.contains("<label"), "{unlabelled}");
    assert!(
        unlabelled.contains(
            "aria-label=\"body\" data-livecell-invalid-for=\"body\" input=\"body-value\""
        ),
        "{unlabelled}"
    );
}

#[test]
fn stored_html_only_reaches_the_hidden_input_value_escaped() {
    let html = strip_kx_anchors(
        &RichText::make("body")
            .value("<img src=x onerror=alert(1)>")
            .render_to_string(),
    );
    assert!(html.contains("value=\"&lt;img src=x onerror=alert(1)&gt;\""));
    assert!(!html.contains("<img"));
    // 编辑区必须是空元素：内容由 Trix 从 hidden input 载入，服务端不写任何标记。
    assert!(html.contains("toolbar=\"body-toolbar\"></trix-editor>"));
}

#[test]
fn bridges_trix_change_to_the_model_handler_through_an_input_event() {
    let html = RichText::make("body").live().render_to_string();
    assert!(html.contains("x-data=\"kxedRichtext()\""));
    assert!(html.contains("x-on:trix-change=\"sync()\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert_eq!(html.matches("x-ref=\"richTextValue\"").count(), 1);
    assert_eq!(
        html.matches("data-livecell-model=\"field:body\"").count(),
        1
    );
    let binding = html.find("data-livecell-model").expect("model binding");
    let editor = html.find("<trix-editor").expect("editor element");
    assert!(binding < editor);
}

#[test]
fn default_toolbar_groups_adjacent_tools_and_pushes_history_right() {
    let html = RichText::make("body").render_to_string();
    assert_eq!(html.matches("data-trix-button-group=").count(), 3);
    let text = html
        .find("data-trix-button-group=\"text-tools\"")
        .expect("text tools");
    let block = html
        .find("data-trix-button-group=\"block-tools\"")
        .expect("block tools");
    let spacer = html
        .find("class=\"trix-button-group-spacer\"")
        .expect("history spacer");
    let history = html
        .find("data-trix-button-group=\"history-tools\"")
        .expect("history tools");
    assert!(text < block);
    assert!(block < spacer);
    assert!(spacer < history);
}

#[test]
fn buttons_carry_the_trix_attribute_action_and_key_contract() {
    let html = strip_kx_anchors(&RichText::make("body").render_to_string());
    assert!(html.contains("data-kxed-tooltip-text=\"Bold\""));
    assert!(html.contains(
        "class=\"kxed-rich-text-button\" tabindex=\"-1\" aria-label=\"Bold\" data-trix-attribute=\"bold\" data-trix-key=\"b\" type=\"button\"><svg viewBox=\"0 0 24 24\""
    ));
    assert!(!html.contains("title=\"Bold\""), "{html}");
    assert!(html.contains("aria-label=\"Strike through\" data-trix-attribute=\"strike\""));
    assert!(html.contains("data-trix-action=\"link\" data-trix-attribute=\"href\""));
    assert!(html.contains("data-trix-action=\"increaseNestingLevel\""));
    assert!(html.contains("data-trix-action=\"redo\" data-trix-key=\"shift+z\""));
}

#[test]
fn toolbar_buttons_draw_lucide_icons_and_keep_the_accessible_name() {
    let html = RichText::make("body").render_to_string();
    assert!(!html.contains("viewBox=\"0 0 16 16\""), "{html}");
    for (label, action) in [
        ("Decrease indent", "decreaseNestingLevel"),
        ("Increase indent", "increaseNestingLevel"),
    ] {
        let start = html
            .find(&format!("aria-label=\"{label}\""))
            .expect("indent button");
        let button = &html[start..start + html[start..].find("</button>").expect("closed")];
        assert!(button.contains(&format!("data-trix-action=\"{action}\"")));
        assert!(button.contains("<svg viewBox=\"0 0 24 24\""), "{button}");
        assert!(button.contains("aria-hidden=\"true\""), "{button}");
        assert!(
            !button.contains("-&gt;") && !button.contains("&lt;-"),
            "{button}"
        );
    }
    assert_eq!(
        html.matches("<svg viewBox=\"0 0 24 24\"").count(),
        RichTextTool::DEFAULT.len()
    );
    for tool in RichTextTool::DEFAULT {
        assert_eq!(tool.symbol_key(), None);
    }
}

#[test]
fn link_dialog_appears_only_with_the_link_tool_and_never_blocks_form_submit() {
    let with_link = strip_kx_anchors(&RichText::make("body").render_to_string());
    assert!(with_link.contains(
        "<input class=\"trix-input trix-input--dialog\" aria-label=\"URL\" data-trix-input=\"\" data-trix-validate-href=\"\" name=\"href\" placeholder=\"https://\" type=\"url\">"
    ));
    assert!(with_link.contains("data-trix-dialog=\"href\" data-trix-dialog-attribute=\"href\""));
    assert!(with_link.contains("data-trix-method=\"setAttribute\""));
    assert!(with_link.contains("data-trix-method=\"removeAttribute\""));

    let without_link = RichText::make("body")
        .toolbar(&[RichTextTool::Bold, RichTextTool::Italic])
        .render_to_string();
    assert!(!without_link.contains("data-trix-dialog"));
    assert!(!without_link.contains("trix-button-group-spacer"));
    assert_eq!(without_link.matches("data-trix-button-group=").count(), 1);
}

#[test]
fn dialog_labels_are_configurable() {
    let html = RichText::make("body")
        .link_label("插入链接")
        .unlink_label("取消链接")
        .url_label("链接地址")
        .url_placeholder("https://example.com")
        .render_to_string();
    assert!(html.contains("value=\"插入链接\""));
    assert!(html.contains("value=\"取消链接\""));
    assert!(html.contains("aria-label=\"链接地址\""));
    assert!(html.contains("placeholder=\"https://example.com\""));
}

#[test]
fn disabled_locks_the_editor_and_the_toolbar() {
    let html = RichText::make("body").disabled().render_to_string();
    assert!(html.contains("contenteditable=\"false\""));
    assert!(html.contains("aria-disabled=\"true\""));
    assert!(!html.contains("aria-readonly"));
    assert!(html.contains("data-trix-key=\"b\" disabled type=\"button\""));
    assert!(!html.contains("data-trix-action"));
    assert!(html.contains("<input id=\"body-value\" disabled name=\"body\" type=\"hidden\""));
    assert!(!html.contains("<trix-editor id=\"body\" class=\"kxed-input kxed-rich-text\" disabled"));
}

#[test]
fn readonly_locks_the_editor_and_the_toolbar_and_marks_the_editor_readonly() {
    let html = RichText::make("body").readonly().render_to_string();
    assert!(html.contains("contenteditable=\"false\""));
    assert!(html.contains("aria-readonly=\"true\""));
    assert!(!html.contains("aria-disabled"));
    assert!(html.contains("data-trix-key=\"b\" disabled type=\"button\""));
    assert!(!html.contains("data-trix-action"));
}

#[test]
fn an_editable_rich_text_leaves_contenteditable_to_trix() {
    let html = RichText::make("body").render_to_string();
    assert!(!html.contains("contenteditable"));
    assert!(!html.contains("aria-readonly"));
    assert!(!html.contains("aria-disabled"));
}

#[test]
fn empty_toolbar_still_renders_the_element_trix_needs() {
    let html = strip_kx_anchors(&RichText::make("body").toolbar(&[]).render_to_string());
    assert!(html.contains("<trix-toolbar id=\"body-toolbar\" class=\"kxed-rich-text-toolbar\">"));
    assert!(html.contains("toolbar=\"body-toolbar\""));
    assert!(!html.contains("kxed-rich-text-button"));
}

#[test]
fn placeholder_and_validation_state_land_on_the_visible_editor() {
    let html = RichText::make("body")
        .placeholder("Write something")
        .required()
        .error("Body is required")
        .render_to_string();
    let editor = html.find("<trix-editor").expect("editor element");
    let placeholder = html
        .find("placeholder=\"Write something\"")
        .expect("placeholder on the editor");
    assert!(editor < placeholder);
    assert!(html.contains("aria-invalid=\"true\""));
    assert!(html.contains("aria-required=\"true\""));
    assert!(html.contains("kxed-field-invalid"));
}

#[test]
fn field_carries_trix_and_the_rich_text_stylesheet() {
    let (_, assets) =
        RichText::make("body").render_schema_with_assets(&crate::sdui::schema::ClosureCtx::empty());
    let style = |name: &str| {
        assets.iter().any(
            |asset| matches!(asset, ViewAsset::StyleSheet { href, .. } if href.ends_with(name)),
        )
    };
    assert!(style("richtext.css"), "{assets:?}");
    assert!(style("overlay.css"), "toolbar tooltips: {assets:?}");
    let scripts: Vec<_> = assets
        .iter()
        .filter_map(|asset| match asset {
            ViewAsset::Script { src, .. } => Some(src.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        scripts
            .iter()
            .any(|src| src.ends_with("vendor/trix.umd.min.js")),
        "{assets:?}"
    );
    assert!(
        scripts
            .iter()
            .any(|src| src.ends_with("kxed-sdui-components.js")),
        "{assets:?}"
    );
}

/// 打开重挂捕获的一次渲染：runtime 只从 input、select、textarea 读值，因此 wire 属性必须全部落在 hidden input 上。
fn render_with_restore(field: RichText) -> String {
    let errors = std::collections::BTreeMap::new();
    let state = serde_json::json!({});
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = crate::sdui::schema::ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        true,
    );
    field.render_schema_to_string(&ctx)
}

#[test]
fn every_wire_attribute_stays_on_the_value_carrier() {
    let html = render_with_restore(RichText::make("body").live());
    let editor = html.find("<trix-editor").expect("editor element");
    for attribute in [
        "data-livecell-model=\"field:body\"",
        "data-livecell-events=",
        "data-livecell-debounce=",
        "data-livecell-restore=\"field:body\"",
    ] {
        assert_eq!(html.matches(attribute).count(), 1, "{attribute}\n{html}");
        let position = html.find(attribute).expect("wire attribute");
        assert!(position < editor, "{attribute}\n{html}");
    }
}

#[test]
fn quoted_markup_cannot_break_out_of_the_value_attribute() {
    let html = RichText::make("body")
        .value("<a href=\"x\" onmouseover='alert(1)'>hi</a>")
        .render_to_string();
    assert!(
        html.contains(
            "value=\"&lt;a href=&quot;x&quot; onmouseover=&#39;alert(1)&#39;&gt;hi&lt;/a&gt;\""
        ),
        "{html}"
    );
    assert!(!html.contains("onmouseover=\"alert"), "{html}");
    assert!(!html.contains("<a href"), "{html}");
}
