use super::support::message;
use super::*;
use crate::{ComponentCall, Html, LiveResult};
use serde_json::json;

const ITEMS: usize = 300;

struct Log;

impl LiveComponent for Log {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let count = event.payload["count"].as_u64().unwrap_or_default();
        for index in 0..count {
            ctx.append_html(
                "log",
                Html::dangerously_from_raw(format!("<li>{index}</li>")),
            );
        }
        ctx.skip_render();
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::dangerously_from_raw("<ol data-livecell-id=\"log\" id=\"lc-log\"></ol>")
    }
}

fn append(mounted: &MountedPage, count: usize) -> ClientMessage {
    ClientMessage {
        event_id: format!("append-{count}"),
        calls: vec![ComponentCall {
            method: "append".to_string(),
            params: vec![json!({"count": count})],
            metadata: json!({}),
        }],
        ..message(mounted)
    }
}

async fn mounted() -> (LivecellRuntime, MountedPage, Viewer) {
    let runtime = LivecellRuntime::default();
    runtime.page("/log", || Log).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/log", None, viewer.clone()).await.unwrap();
    (runtime, mounted, viewer)
}

fn appended(effects: &[Effect]) -> Vec<(String, String)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Append { target, html } => Some((target.clone(), html.clone())),
            _ => None,
        })
        .collect()
}

fn items(range: std::ops::Range<usize>) -> String {
    range.map(|index| format!("<li>{index}</li>")).collect()
}

#[tokio::test]
async fn append_html_frames_arrive_in_call_order_before_the_receipt() {
    let (runtime, mounted, viewer) = mounted().await;
    let (sender, mut frames) = tokio::sync::mpsc::unbounded_channel();
    let command = runtime.check_command(append(&mounted, 3)).unwrap();
    let receipt = runtime
        .handle_decoded_with_frames(command, &viewer, sender)
        .await
        .unwrap();

    let mut seen = Vec::new();
    while let Ok(frame) = frames.try_recv() {
        assert_eq!(frame.response.event_id, None, "a frame is not the receipt");
        assert_eq!(frame.response.page, mounted.page);
        assert_eq!(frame.response.revision, mounted.revision);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&frame.bytes).unwrap()["effects"][0]
                ["kind"],
            "append"
        );
        seen.extend(appended(&frame.response.effects));
    }
    let expected: Vec<_> = (0..3)
        .map(|index| ("log".to_string(), format!("<li>{index}</li>")))
        .collect();
    assert_eq!(
        seen, expected,
        "every frame was queued before the receipt returned"
    );
    assert_eq!(receipt.response.event_id.as_deref(), Some("append-3"));
    assert!(appended(&receipt.response.effects).is_empty());
}

#[tokio::test]
async fn append_html_beyond_the_frame_budget_rides_on_the_receipt() {
    let (runtime, mounted, viewer) = mounted().await;
    let (sender, mut frames) = tokio::sync::mpsc::unbounded_channel();
    let command = runtime.check_command(append(&mounted, ITEMS)).unwrap();
    let receipt = runtime
        .handle_decoded_with_frames(command, &viewer, sender)
        .await
        .unwrap();

    let mut streamed = String::new();
    let mut count = 0;
    while let Ok(frame) = frames.try_recv() {
        count += 1;
        streamed.extend(
            appended(&frame.response.effects)
                .into_iter()
                .map(|(_, html)| html),
        );
    }
    assert_eq!(count, crate::runtime::frames::MAX_APPEND_FRAMES);
    assert_eq!(streamed, items(0..count));
    assert_eq!(
        appended(&receipt.response.effects),
        [("log".to_string(), items(count..ITEMS))],
        "the rest is merged into one effect on the receipt"
    );
}

#[tokio::test]
async fn append_html_without_a_frame_channel_precedes_the_page_morph_on_the_receipt() {
    struct Rendered;
    impl LiveComponent for Rendered {
        async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
            ctx.append_html("log", Html::dangerously_from_raw("<li>a</li>"));
            ctx.append_html("other", Html::dangerously_from_raw("<p>x</p>"));
            ctx.append_html("log", Html::dangerously_from_raw("<li>b</li>"));
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> Html {
            Html::dangerously_from_raw("<ol data-livecell-id=\"log\" id=\"lc-log\"></ol>")
        }
    }
    let runtime = LivecellRuntime::default();
    runtime.page("/rendered", || Rendered).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/rendered", None, viewer.clone())
        .await
        .unwrap();
    let receipt = runtime.handle(append(&mounted, 0), &viewer).await.unwrap();
    assert!(matches!(
        &receipt.effects[..],
        [Effect::Append { target: log, html: lines }, Effect::Append { target: other, .. }, Effect::Morph { target: page, .. }]
            if log == "log" && lines == "<li>a</li><li>b</li>" && other == "other" && page == &mounted.page
    ));
}
