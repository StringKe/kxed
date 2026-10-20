//! 禁用或只读的组合字段：页面上没有集合按钮，绕过页面直接发来的 `$field.*` 写入在 runtime 里不落地，
//! 同一批次里可编辑字段的写入照常生效。

use super::support::{call, morph_html};
use kxed_livecell_sdui::*;
use kxed_livecell_sdui::{FIELD_ADD, FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT};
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

/// 只读与禁用的普通字段和禁用的 TagsInput 同一种语义：浏览器的 `field:` 写入不落地，handler 经 `write_field` 写入照常落地。
struct ReadonlyFields;

impl LiveComponent for ReadonlyFields {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "recalc" => ctx.write_field("code", json!("server")),
            target if target.starts_with("field:") => {}
            target => return Err(LiveError::not_found(format!("unexpected {target}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: kxed_livecell_sdui::RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(TextInput::make("code").value("A-1").readonly()),
            ctx.render(TextInput::make("internal").value("secret").disabled()),
            ctx.render(
                TagsInput::make("tags")
                    .values(vec!["base".to_string()])
                    .disabled(),
            ),
            ctx.render(TextInput::make("note")),
        ])
    }
}

#[tokio::test]
async fn readonly_and_disabled_fields_drop_browser_writes_and_take_server_writes() {
    let runtime = LivecellRuntime::default();
    runtime.page("/readonly", || ReadonlyFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/readonly", None, viewer.clone())
        .await
        .unwrap();
    let mut message = call(&mounted, "readonly-1", "recalc", Vec::new());
    message.calls.clear();
    message.updates = [
        ("field:code", json!("hacked")),
        ("field:internal", json!("leaked")),
        ("field:tags", json!(["forged"])),
        ("field:note", json!("kept")),
    ]
    .into_iter()
    .map(|(path, value)| ComponentUpdate {
        path: path.to_string(),
        value,
    })
    .collect();
    let reply = runtime.handle(message, &viewer).await.unwrap();
    assert!(reply.error.is_none(), "{:?}", reply.error);
    let html = morph_html(&reply);
    assert!(html.contains("value=\"kept\""), "{html}");
    assert!(html.contains("value=\"A-1\""), "{html}");
    for forged in ["hacked", "leaked", "forged"] {
        assert!(!html.contains(forged), "{forged} in {html}");
    }

    let mut recalc = call(&mounted, "readonly-2", "recalc", Vec::new());
    recalc.revision = reply.revision;
    let reply = runtime.handle(recalc, &viewer).await.unwrap();
    assert!(reply.error.is_none(), "{:?}", reply.error);
    assert!(morph_html(&reply).contains("value=\"server\""));
}

/// 按行锁定的子字段：首行单价只读。锁定按条目身份登记，同一条消息里先 reorder 再按新位置写，
/// 或用带前导零的下标写，都不落地。
struct PricedLines;

impl LiveComponent for PricedLines {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Err(LiveError::not_found(format!("unexpected {}", event.target)))
    }

    fn render(&self, ctx: kxed_livecell_sdui::RenderCtx<'_>) -> Html {
        let price = TextInput::make("price")
            .readonly_if(|ctx: &ClosureCtx<'_>| ctx.get("id") == Some(&json!("a")));
        ctx.render(Repeater::make("lines").schema(Schema::new().component(price)))
    }

    fn schema_state(&self) -> serde_json::Value {
        json!({"lines": [{"id": "a", "price": "a-price"}, {"id": "b", "price": "b-price"}]})
    }
}

#[tokio::test]
async fn row_locks_follow_the_item_through_a_reorder_and_reject_leading_zero_indices() {
    let runtime = LivecellRuntime::default();
    runtime.page("/priced", || PricedLines).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/priced", None, viewer.clone())
        .await
        .unwrap();
    assert!(mounted.html.__rendered().contains("readonly"));

    let reorder = vec![json!("lines"), json!(0), json!(1), json!({"id": "a"})];
    let mut message = call(&mounted, "priced-1", FIELD_REORDER, reorder);
    message.updates = vec![ComponentUpdate {
        path: "field:lines.00.price".to_string(),
        value: json!("forged-0"),
    }];
    message.calls.extend(
        [
            vec![json!("lines.1.price"), json!("forged-1")],
            vec![json!("lines.01.price"), json!("forged-2")],
            vec![json!("lines.0.price"), json!("b-new")],
        ]
        .into_iter()
        .map(|params| ComponentCall {
            method: FIELD_SELECT.to_string(),
            params,
            metadata: json!({}),
        }),
    );
    let reply = runtime.handle(message, &viewer).await.unwrap();
    assert!(reply.error.is_none(), "{:?}", reply.error);
    let html = morph_html(&reply);
    let b = html
        .find("value=\"b-new\"")
        .unwrap_or_else(|| panic!("{html}"));
    let a = html
        .find("value=\"a-price\"")
        .unwrap_or_else(|| panic!("{html}"));
    assert!(b < a, "reorder 之后 b 行在前：{html}");
    assert!(!html.contains("forged"), "{html}");
}

/// 没有 `id` 的行：第 2 行单价只读，锁定按现算的身份登记。集合参数不带身份时，先按位置 remove 或 reorder
/// 再按新位置写，同样不落地。
struct UnkeyedLines;

impl LiveComponent for UnkeyedLines {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Err(LiveError::not_found(format!("unexpected {}", event.target)))
    }

    fn render(&self, ctx: kxed_livecell_sdui::RenderCtx<'_>) -> Html {
        let price = TextInput::make("price")
            .readonly_if(|ctx: &ClosureCtx<'_>| ctx.get("kind") == Some(&json!("fixed")));
        ctx.render(Repeater::make("lines").schema(Schema::new().component(price)))
    }

    fn schema_state(&self) -> serde_json::Value {
        json!({"lines": [
            {"kind": "open", "price": "p1"},
            {"kind": "fixed", "price": "p2"},
            {"kind": "open", "price": "p3"},
        ]})
    }
}

#[tokio::test]
async fn row_locks_without_ids_follow_the_item_through_a_positional_remove_or_reorder() {
    for (collection, edited) in [
        (vec![json!("lines"), json!(0)], "lines.1.price"),
        (vec![json!("lines"), json!(0), json!(1)], "lines.1.price"),
    ] {
        let method = if collection.len() == 2 {
            FIELD_REMOVE
        } else {
            FIELD_REORDER
        };
        let runtime = LivecellRuntime::default();
        runtime.page("/unkeyed", || UnkeyedLines).unwrap();
        let viewer = Viewer::anonymous();
        let mounted = runtime
            .mount("/unkeyed", None, viewer.clone())
            .await
            .unwrap();
        let mut message = call(&mounted, "unkeyed-1", method, collection);
        message.calls.extend(
            [
                vec![json!("lines.0.price"), json!("forged")],
                vec![json!(edited), json!("edited")],
            ]
            .into_iter()
            .map(|params| ComponentCall {
                method: FIELD_SELECT.to_string(),
                params,
                metadata: json!({}),
            }),
        );
        let reply = runtime.handle(message, &viewer).await.unwrap();
        assert!(reply.error.is_none(), "{method}: {:?}", reply.error);
        let html = morph_html(&reply);
        assert!(!html.contains("forged"), "{method}: {html}");
        assert!(html.contains("value=\"p2\""), "{method}: {html}");
        assert!(html.contains("value=\"edited\""), "{method}: {html}");
    }
}
