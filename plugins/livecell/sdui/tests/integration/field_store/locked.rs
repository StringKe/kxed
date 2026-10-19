//! 禁用或只读的组合字段：页面上没有集合按钮，绕过页面直接发来的 `$field.*` 写入在 runtime 里不落地，
//! 同一批次里可编辑字段的写入照常生效。

use super::support::{call, morph_html};
use kxed_livecell_sdui::*;
use kxed_livecell_sdui::{FIELD_ADD, FIELD_SELECT};
use serde_json::json;

struct LockedFields;

impl LiveComponent for LockedFields {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Err(LiveError::not_found(format!("unexpected {}", event.target)))
    }

    fn render(&self, ctx: kxed_livecell_sdui::RenderCtx<'_>) -> Html {
        let line = || Schema::new().component(TextInput::make("qty"));
        Html::fragment([
            ctx.render(Repeater::make("lines").schema(line()).disabled()),
            ctx.render(KeyValue::make("meta").readonly()),
            ctx.render(
                Builder::make("content")
                    .types([BuilderType::new("hero", "Hero")
                        .schema(Schema::new().component(TextInput::make("headline")))])
                    .disabled(),
            ),
            ctx.render(FileUpload::make("files").multiple().disabled()),
            ctx.render(Repeater::make("open").schema(line())),
        ])
    }
}

#[tokio::test]
async fn locked_collections_render_no_buttons_and_drop_direct_writes() {
    let runtime = LivecellRuntime::default();
    runtime.page("/locked", || LockedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/locked", None, viewer.clone())
        .await
        .unwrap();
    let html = mounted.html.__rendered();
    assert_eq!(
        html.matches("data-livecell-click=\"$field.add\"").count(),
        1,
        "只有可编辑的 open 带新增按钮：{html}"
    );
    assert!(!html.contains("kxed-key-value-add"), "{html}");
    assert!(!html.contains("kxed-builder-types"), "{html}");
    assert!(html.contains("type=\"file\""), "{html}");

    let mut message = call(&mounted, "locked-1", FIELD_ADD, vec![json!("lines")]);
    message.calls.extend(
        [
            (FIELD_ADD, vec![json!("meta")]),
            (FIELD_ADD, vec![json!("content"), json!("hero")]),
            (FIELD_SELECT, vec![json!("files"), json!([])]),
            (FIELD_ADD, vec![json!("open")]),
        ]
        .into_iter()
        .map(|(method, params)| ComponentCall {
            method: method.to_string(),
            params,
            metadata: json!({}),
        }),
    );
    let reply = runtime.handle(message, &viewer).await.unwrap();
    assert!(reply.error.is_none());
    let html = morph_html(&reply);
    assert!(html.contains("name=\"open.0.qty\""), "{html}");
    for locked in [
        "name=\"lines.0.qty\"",
        "name=\"meta[0][key]\"",
        "data-builder-type=\"hero\"",
    ] {
        assert!(!html.contains(locked), "{locked} in {html}");
    }
}
