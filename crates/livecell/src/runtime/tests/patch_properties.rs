use super::*;
use crate::{BlockSnapshot, PatchOp};
use kxed_view::prelude::*;
use proptest::prelude::*;
use serde_json::json;
use std::future::Future;

const TOPIC: &str = "public:patch-label";

#[derive(Default)]
struct Label {
    text: String,
    snapshot: bool,
}

impl Label {
    fn view(&self) -> impl View + '_ {
        let text = self.text.as_str();
        view! { <p>{text}</p> }
    }
}

impl LiveComponent for Label {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        ctx.subscribe(TOPIC);
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, _: &mut EventCtx<'_>) -> crate::LiveResult {
        self.text = event.payload["text"].as_str().unwrap().to_owned();
        self.snapshot = event.payload["snapshot"].as_bool().unwrap_or(false);
        Ok(())
    }

    async fn info(
        &mut self,
        message: &crate::TopicMessage,
        _: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        self.text = message.payload.as_str().unwrap().to_owned();
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl crate::RenderSsr {
        self.view()
    }

    fn snapshot(&self, _: RenderCtx<'_>) -> Option<BlockSnapshot> {
        self.snapshot.then(|| self.view().snapshot())
    }
}

fn run(future: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future);
}

fn paragraph(text: &str) -> String {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!("<p><!--kx:t-->{escaped}<!--/kx:t--></p>")
}

/// 返回这次回执之后的补丁序号：文字没变时回执可以什么都不带，序号不动。
fn text_patch(effects: &[Effect], seq: u32, before: &str, after: &str) -> u32 {
    if before == after && effects.is_empty() {
        return seq;
    }
    let [Effect::Patch { frame, .. }] = effects else {
        panic!("应收到一帧补丁，实际收到 {effects:?}");
    };
    assert_eq!((frame.base_seq, frame.next_seq), (seq, seq + 1));
    if before == after {
        assert!(frame.ops.is_empty());
    } else {
        assert_eq!(
            frame.ops,
            vec![PatchOp::SetText {
                slot: 0,
                text: after.to_owned()
            }]
        );
    }
    seq + 1
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn row_events_survive_reordering_even_for_previously_colliding_keys(
        extra in prop::collection::btree_set(0u64..100, 0..12),
        rotate in 0usize..14,
        pair in prop::sample::select(vec![[8_942u64, 16_615], [70_501, 71_657]]),
    ) {
        use kxed_view::render::Event;

        fn buttons(rows: &[u64], hit: Signal<Vec<u64>>) -> impl View + '_ {
            view! {
                <section>
                    @for id in rows key=*id {
                        <button on:click=move || hit.update(|log| log.push(*id))>{*id}</button>
                    }
                </section>
            }
        }

        with_runtime(&mut ScopedRuntime::new(), || {
            let hit = signal(Vec::new());
            let mut keys = pair.to_vec();
            keys.extend(extra);
            let html = buttons(&keys, hit).render_to_string();
            let events: Vec<u32> = html.split("data-kx-on-click=\"").skip(1)
                .map(|s| s.split('"').next().unwrap().parse().unwrap()).collect();
            prop_assert_eq!(events.len(), keys.len());
            prop_assert_ne!(events[0], events[1]);
            let mut reordered = keys.clone();
            let len = reordered.len();
            reordered.rotate_left(rotate % len);
            for (&key, &event) in keys.iter().zip(&events).take(2) {
                buttons(&reordered, hit).dispatch_event(event, &Event::click());
                prop_assert_eq!(hit.get(), vec![key]);
                hit.set(Vec::new());
                let remaining = reordered.iter().copied().filter(|id| *id != key).collect::<Vec<_>>();
                buttons(&remaining, hit).dispatch_event(event, &Event::click());
                prop_assert!(hit.get().is_empty());
            }
            Ok(())
        })?;
    }

    #[test]
    fn dynamic_children_use_their_html_renderer_even_when_display_is_available(
        text in "[a-z中🚀<>&]{0,32}",
    ) {
        struct RichText(String);

        impl std::fmt::Display for RichText {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl RenderSsr for RichText {
            fn render_to(&self, sink: &mut RenderSink<'_>) {
                sink.buf.push_static("<strong>");
                sink.buf.push_escaped(&self.0);
                sink.buf.push_static("</strong>");
            }
        }

        let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let child = RichText(text);
        let html = view! { <p>{&child}</p> }.render_to_string();
        prop_assert_eq!(html, format!("<p><!--kx:t--><strong>{escaped}</strong><!--/kx:t--></p>"));
    }

    #[test]
    fn live_test_html_matches_each_patch_and_its_replayed_receipt(
        edits in prop::collection::vec("[a-z中🚀<>&]{0,16}", 1..10),
    ) {
        run(async {
            let runtime = LivecellRuntime::default();
            runtime.page("/label", Label::default).unwrap();
            let mut page = runtime.test("/label", Viewer::anonymous()).await.unwrap();
            let (mut previous, mut seq) = (String::new(), 0);
            for (round, text) in edits.into_iter().enumerate() {
                let reply = page.call("edit", [json!({"text": text})]).await.unwrap();
                assert!(reply.error.is_none());
                let next = text_patch(&reply.effects, seq, &previous, &text);
                assert!(page.html().contains(&paragraph(&text)), "当前页面为 {}", page.html());
                let replay = page.resend().await.unwrap();
                assert_eq!(replay.revision, round as u64 + 1);
                assert_eq!(text_patch(&replay.effects, seq, &previous, &text), next);
                assert!(page.html().contains(&paragraph(&text)));
                (previous, seq) = (text, next);
            }
        });
    }

    #[test]
    fn switching_back_to_snapshot_refreshes_the_rendered_baseline(
        edits in prop::collection::vec((any::<bool>(), 0u8..5), 1..16),
    ) {
        run(async {
            let runtime = LivecellRuntime::default();
            runtime.page("/label", || Label { text: "0".into(), snapshot: true }).unwrap();
            let mut page = runtime.test("/label", Viewer::anonymous()).await.unwrap();
            let (mut baseline, mut previous, mut seq) = (true, "0".to_owned(), 0);
            let tail = [(false, 1), (true, 0), (true, 2)];
            for (snapshot, value) in edits.into_iter().chain(tail) {
                let text = value.to_string();
                let reply = page.call("edit", [json!({"text": text, "snapshot": snapshot})]).await.unwrap();
                assert!(reply.error.is_none());
                if snapshot && !baseline {
                    assert!(matches!(&reply.effects[..], [Effect::Morph { html, .. }]
                        if html.contains(&paragraph(&text))), "{:?}", reply.effects);
                } else {
                    seq = text_patch(&reply.effects, seq, &previous, &text);
                }
                previous = text;
                baseline = snapshot;
            }
        });
    }

    #[test]
    fn reconnect_after_pushed_morph_uses_the_latest_label(
        edits in prop::collection::vec(0u8..5, 0..8),
        label in "[a-z中🚀<>&]{1,16}",
        include_seq in any::<bool>(),
    ) {
        run(async {
            let runtime = LivecellRuntime::default();
            runtime.page("/label", Label::default).unwrap();
            let viewer = Viewer::anonymous();
            let mounted = runtime.mount("/label", None, viewer.clone()).await.unwrap();
            let connect = async |revision, last_applied_seq| {
                let mut msg = support::message(&mounted);
                msg.kind = ClientKind::Connect;
                msg.target = "connect".into();
                msg.revision = revision;
                msg.calls.clear();
                msg.last_applied_seq = last_applied_seq;
                connection::connect_attached(&runtime, msg, &viewer).await
            };
            let mut socket = connect(0, None).await;
            let mut before = String::new();
            let (mut seq, mut revision) = (0, 0);
            for value in edits {
                let text = value.to_string();
                let mut msg = support::message(&mounted);
                msg.event_id = format!("edit-{revision}");
                msg.revision = revision;
                msg.calls[0].params.push(json!({"text": text}));
                let reply = runtime.handle(msg, &viewer).await.unwrap();
                seq = text_patch(&reply.effects, seq, &before, &text);
                before = text;
                revision += 1;
            }
            runtime.publish(TOPIC, "edit", json!(label)).await.unwrap();
            let push = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.receiver.recv())
                .await.unwrap().unwrap();
            let dropped = runtime.push_response(&socket.session, &socket.page, &viewer, &push).await.unwrap();
            assert!(matches!(&dropped.effects[..], [Effect::Morph { html, .. }]
                if html.contains(&paragraph(&label))));
            runtime.disconnect(&socket.session, &socket.page);
            drop(socket);
            let resumed = connect(revision, include_seq.then_some(seq)).await;
            assert!(matches!(&resumed.response.effects[..], [Effect::Morph { html, .. }]
                if html.contains(&paragraph(&label))), "{:?}", resumed.response.effects);
        });
    }
}
