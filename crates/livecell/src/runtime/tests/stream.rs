use super::support::message;
use super::*;
use crate::{ComponentCall, Lazy, LiveResult, RenderSink, StreamAt, ViewAsset};
use serde_json::json;

struct Chat(usize);

impl LiveComponent for Chat {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.0 += 1;
        ctx.stream_insert(
            "messages",
            "m1",
            Lazy(|sink: &mut RenderSink<'_>| {
                sink.push_asset(ViewAsset::StyleSheet {
                    href: "https://example.test/plugin.css".to_owned(),
                    integrity: None,
                });
                sink.buf.push_static("<li>hi</li>");
            }),
            StreamAt::start().limit(20),
        );
        ctx.stream_delete("messages", "m0");
        if event.target == "invalid" {
            ctx.add_error("body", "required");
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        let list = "<ul data-kxed-stream=\"messages\"></ul>";
        crate::PreEscaped(format!("{list}<p>{} sent</p>", self.0))
    }
}

fn call(mounted: &MountedPage, method: &str, revision: u64) -> ClientMessage {
    ClientMessage {
        event_id: format!("{method}-{revision}"),
        revision,
        calls: vec![ComponentCall {
            method: method.to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        ..message(mounted)
    }
}

fn kinds(response: &ServerMessage) -> Vec<String> {
    response
        .effects
        .iter()
        .map(|effect| {
            serde_json::to_value(effect).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn stream_effects_follow_the_page_morph_and_survive_an_authoritative_render() {
    let runtime = LivecellRuntime::default();
    runtime.page("/chat", || Chat(0)).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/chat", None, viewer.clone()).await.unwrap();

    let sent = runtime
        .handle(call(&mounted, "send", 0), &viewer)
        .await
        .unwrap();
    assert_eq!(kinds(&sent), ["morph", "stream_insert", "stream_delete"]);
    assert!(matches!(
        &sent.effects[1],
        Effect::StreamInsert { name, key, at, .. }
            if name == "messages" && key == "m1" && at.is_start() && at.max_items() == Some(20)
    ));
    assert_eq!(sent.assets.len(), 1, "the inserted item brings its style");

    let invalid = runtime
        .handle(call(&mounted, "invalid", 1), &viewer)
        .await
        .unwrap();
    assert_eq!(
        kinds(&invalid),
        ["morph", "stream_insert", "stream_delete", "validation"],
        "validation re-renders the page but keeps the list changes the handler made"
    );
    assert_eq!(invalid.assets.len(), 1);
}

#[tokio::test]
async fn a_broadcast_stream_insert_is_checked_like_any_push() {
    let runtime = LivecellRuntime::default();
    let insert = |name: &str, html: &str| Effect::StreamInsert {
        name: name.to_string(),
        key: "m1".to_string(),
        html: html.to_string(),
        at: StreamAt::end(),
    };
    for html in ["<li>hi</li>", "<!-- row --><li>hi</li>", "text <b>bold</b>"] {
        let delivered = runtime.broadcast("room", insert("messages", html)).await;
        assert_eq!(delivered.unwrap(), 0, "{html}");
    }
    assert!(matches!(
        runtime.broadcast("room", insert("", "<li>hi</li>")).await,
        Err(RuntimeError::InvalidResponse("stream name"))
    ));
    for html in [
        "",
        "just text",
        "<!-- <li>hidden</li> -->",
        "</li>",
        "a < b",
    ] {
        assert!(
            matches!(
                runtime.broadcast("room", insert("messages", html)).await,
                Err(RuntimeError::InvalidResponse("stream item html"))
            ),
            "{html:?} has no element to insert"
        );
    }
}

struct EmptyItem;

impl LiveComponent for EmptyItem {
    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        ctx.stream_insert("messages", "m1", "no element", StreamAt::end());
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        crate::PreEscaped("<ul data-kxed-stream=\"messages\"></ul>")
    }
}

#[tokio::test]
async fn a_stream_insert_without_an_element_fails_the_command_like_any_invalid_effect() {
    let runtime = LivecellRuntime::default();
    runtime.page("/empty", || EmptyItem).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/empty", None, viewer.clone()).await.unwrap();
    let response = runtime
        .handle(call(&mounted, "send", 0), &viewer)
        .await
        .unwrap();
    let error = response
        .error
        .clone()
        .expect("the receipt carries a terminal error");
    assert!(error.message.contains("stream item html"), "{error:?}");
    assert!(
        !kinds(&response).contains(&"stream_insert".to_string()),
        "the rejected item is not sent to the browser"
    );
}
