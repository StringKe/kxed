use super::{Builder, BuilderBlock, BuilderType};
use crate::sdui::schema::{AsField, ClosureCtx};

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
use crate::sdui::{
    render_to_string, Dehydrator, PreEscaped, RenderOperation, Schema, SchemaComponentExt,
    TextInput, Validator, Viewer,
};
use serde_json::json;
use std::collections::BTreeMap;

fn with_state(state: serde_json::Value, body: impl Fn(&ClosureCtx<'_>) -> String) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    body(&ctx)
}

fn escaped_preview(text: &str) -> PreEscaped<String> {
    PreEscaped(render_to_string(|s| s.buf.push_escaped(text)))
}

fn hero() -> BuilderType {
    BuilderType::new("hero", "Hero")
        .icon(PreEscaped("<svg></svg>".to_string()))
        .schema(Schema::new().component(TextInput::make("headline")))
        .preview(|ctx: &ClosureCtx<'_>| {
            escaped_preview(
                ctx.get("headline")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default(),
            )
        })
}

#[test]
fn block_type_icons_reach_both_the_picker_and_the_block_header() {
    let html = strip_kx_anchors(&with_state(
        json!({"content": [{"id": "1", "kind": "hero", "headline": "Ship it"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([hero()])
                .render_schema_to_string(ctx)
        },
    ));
    assert_eq!(
        html.matches("class=\"kxed-builder-icon\"").count(),
        1,
        "{html}"
    );
    assert_eq!(html.matches("<svg></svg>").count(), 2, "{html}");
    assert!(
        html.contains("class=\"kxed-builder-label\">Hero</span>"),
        "{html}"
    );
}

#[test]
fn collapsible_blocks_only_move_local_alpine_state() {
    let html = with_state(
        json!({"content": [{"id": "1", "kind": "hero"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([hero()])
                .collapsed()
                .render_schema_to_string(ctx)
        },
    );
    assert!(html.contains("x-data=\"{open:false}\""), "{html}");
    assert!(html.contains("x-on:click=\"open=!open\""), "{html}");
    assert!(html.contains("class=\"kxed-builder-body\""), "{html}");
    assert!(html.contains("x-show=\"open\""), "{html}");
    assert!(
        html.contains("x-transition:leave=\"kxed-item-body-leave\""),
        "{html}"
    );
}

/// 复制按钮只带块身份，块类型与字段由服务端在应用时从当前块值与渲染登记里取。
#[test]
fn cloning_sends_the_block_identity_to_field_duplicate() {
    let html = with_state(
        json!({"content": [{"id": "9", "kind": "hero", "headline": "Ship it"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([hero()])
                .cloneable()
                .render_schema_to_string(ctx)
        },
    );
    let clone = "aria-label=\"Clone\"";
    let params = "data-livecell-click=\"$field.duplicate\" data-livecell-params=\"[&quot;content&quot;,0,{&quot;id&quot;:&quot;9&quot;}]\"";
    assert!(html.contains(clone), "{html}");
    assert!(html.contains(params), "{html}");
    assert!(!html.contains("&quot;kind&quot;"), "{html}");
}

#[test]
fn cloning_a_block_puts_no_undeclared_fields_on_the_page() {
    let html = with_state(
        json!({"content": [{"id": "9", "kind": "hero", "headline": "Ship it", "owner_id": "secret-owner"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([hero()])
                .cloneable()
                .render_schema_to_string(ctx)
        },
    );
    assert!(html.contains("value=\"Ship it\""), "{html}");
    assert!(!html.contains("secret-owner"), "{html}");
}

#[test]
fn cloning_a_previewed_block_leaves_out_the_form_the_page_did_not_render() {
    let noted = BuilderType::new("hero", "Hero")
        .schema(
            Schema::new()
                .component(TextInput::make("headline"))
                .component(TextInput::make("internal_note")),
        )
        .preview(|ctx: &ClosureCtx<'_>| {
            escaped_preview(
                ctx.get("headline")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default(),
            )
        });
    let html = strip_kx_anchors(&with_state(
        json!({"content": [{"id": "9", "kind": "hero", "headline": "Ship it", "internal_note": "hidden-note"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([noted.clone()])
                .block_previews()
                .cloneable()
                .render_schema_to_string(ctx)
        },
    ));
    assert!(
        html.contains("class=\"kxed-builder-preview\">Ship it</div>"),
        "{html}"
    );
    assert!(
        html.contains("[&quot;content&quot;,0,{&quot;id&quot;:&quot;9&quot;}]"),
        "{html}"
    );
    assert!(!html.contains("hidden-note"), "{html}");
}

#[test]
fn block_ceiling_hides_the_picker_and_still_fails_on_the_server() {
    let html = with_state(
        json!({"content": [{"id": "1", "kind": "hero"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([hero()])
                .max_items(1)
                .render_schema_to_string(ctx)
        },
    );
    assert!(!html.contains("class=\"kxed-builder-types\""), "{html}");

    let errors = with_state(
        json!({"content": [{"id": "1", "kind": "hero"}, {"id": "2", "kind": "hero"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .max_items(1)
                .as_field()
                .validate(ctx)
                .join("|")
        },
    );
    assert_eq!(errors, "The content field must not have more than 1 blocks");
}

#[test]
fn block_label_falls_back_to_content_before_the_kind() {
    let named = strip_kx_anchors(&with_state(
        json!({"content": [{"id": "1", "kind": "hero", "headline": "Ship it"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([BuilderType::new("hero", "")])
                .block_label(|ctx: &ClosureCtx<'_>| {
                    ctx.get("headline")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                })
                .render_schema_to_string(ctx)
        },
    ));
    assert!(
        named.contains("class=\"kxed-builder-label\">Ship it</span>"),
        "{named}"
    );

    let bare = strip_kx_anchors(&with_state(
        json!({"content": [{"id": "1", "kind": "hero"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([BuilderType::new("hero", "")])
                .render_schema_to_string(ctx)
        },
    ));
    assert!(
        bare.contains("class=\"kxed-builder-label\">hero</span>"),
        "{bare}"
    );
}

#[test]
fn declared_blocks_keep_working_with_owned_field_actions() {
    let html = Builder::make("content")
        .blocks([BuilderBlock::make("hero-1", "hero")
            .label("Hero")
            .schema(Schema::new().component(TextInput::make("headline").live()))])
        .types([hero()])
        .render_to_string();
    assert!(html.contains("data-builder-type=\"hero\""), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:content.0.headline\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-click=\"$field.add\""),
        "{html}"
    );
}

#[test]
fn previews_only_replace_the_form_of_blocks_that_declare_one() {
    let html = strip_kx_anchors(&with_state(
        json!({"content": [
            {"id": "1", "kind": "hero", "headline": "Ship it"},
            {"id": "2", "kind": "quote", "body": "Later"},
        ]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([
                    hero(),
                    BuilderType::new("quote", "Quote")
                        .schema(Schema::new().component(TextInput::make("body"))),
                ])
                .block_previews()
                .render_schema_to_string(ctx)
        },
    ));
    assert_eq!(html.matches("kxed-builder-preview").count(), 1, "{html}");
    assert!(
        html.contains("class=\"kxed-builder-preview\">Ship it</div>"),
        "{html}"
    );
    assert!(!html.contains("name=\"content.0.headline\""), "{html}");
    assert!(html.contains("name=\"content.1.body\""), "{html}");
}

#[test]
fn a_preview_is_rendered_as_the_html_the_closure_returns() {
    let html = strip_kx_anchors(&with_state(
        json!({"content": [{"id": "1", "kind": "hero", "headline": "<b>bold</b>"}]}),
        |ctx: &ClosureCtx<'_>| {
            Builder::make("content")
                .types([hero()])
                .block_previews()
                .render_schema_to_string(ctx)
        },
    ));
    // hero 的 preview 闭包已对文本做 HTML 转义，因此记录里的标记留在预览里也只是文本。
    assert!(
        html.contains("class=\"kxed-builder-preview\">&lt;b&gt;bold&lt;/b&gt;</div>"),
        "{html}"
    );
    assert!(!html.contains("<b>bold</b>"), "{html}");
}

/// 块子字段的规则与 disabled 在服务端逐块执行；预览只改变展示，store 里的块值照样受约束。
#[test]
fn block_fields_are_validated_and_dehydrated_on_the_server_even_as_previews() {
    let content = || {
        Builder::make("content")
            .types([BuilderType::new("hero", "Hero")
                .schema(
                    Schema::new()
                        .component(TextInput::make("headline").required())
                        .component(TextInput::make("slug").disabled()),
                )
                .preview(|_: &ClosureCtx<'_>| escaped_preview("preview"))])
            .block_previews()
    };
    let store = json!({"content": [{"id": "1", "kind": "hero", "headline": "", "slug": "forged"}]});
    let errors = Validator::new().field(&content()).run(&store);
    assert_eq!(errors.keys().collect::<Vec<_>>(), ["content.0.headline"]);
    let submitted = Dehydrator::new().field(&content()).apply(&store);
    assert_eq!(
        submitted,
        json!({"content": [{"id": "1", "kind": "hero", "headline": ""}]})
    );
}

/// 声明块按 key 建一次映射再查表：1000 个 store 块对 1000 个声明块，声明 key 的求值次数随块数线性增长，逐块线性查找会到 50 万次以上。
#[test]
fn declared_blocks_are_matched_by_one_key_index() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    const BLOCKS: usize = 1_000;
    let calls = Arc::new(AtomicUsize::new(0));
    let declared = (0..BLOCKS).map(|index| {
        let calls = Arc::clone(&calls);
        let key = move |_: &ClosureCtx<'_>| {
            calls.fetch_add(1, Ordering::SeqCst);
            format!("b{index}")
        };
        BuilderBlock::make(key, "hero")
    });
    let content = Builder::make("content").blocks(declared).types([hero()]);
    let owned: Vec<_> = (0..BLOCKS)
        .map(|index| json!({"id": format!("b{index}"), "kind": "hero", "headline": "h"}))
        .collect();
    let html = with_state(json!({ "content": owned }), |ctx: &ClosureCtx<'_>| {
        content.render_schema_to_string(ctx)
    });
    assert!(
        html.contains("builder:content:b999"),
        "the last block is rendered"
    );
    let calls = calls.load(Ordering::SeqCst);
    assert!(
        calls >= BLOCKS,
        "each declared key is read for the index: {calls}"
    );
    assert!(calls <= 4 * BLOCKS, "key reads grow linearly: {calls}");
}
