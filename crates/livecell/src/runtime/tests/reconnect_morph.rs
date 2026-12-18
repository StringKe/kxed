use super::*;
use crate::{ComponentCall, ConnectOutcome, PatchOp};
use kxed_view::prelude::*;
use proptest::prelude::*;
use serde_json::json;

const RECONNECT_TOPIC: &str = "public:reconnect-morph";

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn reconnect_replays_each_missing_patch_but_only_one_shared_stylesheet(
        changes in prop::collection::vec(any::<bool>(), 1..10),
        cursor in 0u32..10,
    ) {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let runtime = LivecellRuntime::default();
            runtime.page("/room", || ReconnectMorphPage::new("A")).unwrap();
            let viewer = Viewer::anonymous();
            let page = runtime.mount("/room", None, viewer.clone()).await.unwrap();
            let mut frames = Vec::new();
            for (i, flag) in changes.into_iter().enumerate() {
                let target = if flag { "to_c_auto" } else { "to_b_auto" };
                let msg = event_msg(&page, target, &format!("update-{i}"), i as u64);
                let reply = runtime.handle(msg, &viewer).await.unwrap();
                assert!(matches!(&reply.effects[..], [Effect::Patch { .. }]));
                frames.extend(reply.effects);
            }
            let applied = cursor as usize % frames.len();
            let msg = connect_msg(&page, "resume", frames.len() as u64, Some(applied as u32));
            let socket = connection::connect_attached(&runtime, msg, &viewer).await;
            assert_eq!(socket.response.effects, &frames[applied..]);
            assert_eq!(socket.response.assets.len(), 1);
            assert_eq!(socket.response.assets[0].key(), "style:remote:/counter.css");
        });
    }
}

struct ReconnectMorphPage {
    label: String,
}

impl ReconnectMorphPage {
    fn new(label: &str) -> Self {
        Self {
            label: label.to_owned(),
        }
    }
}

impl LiveComponent for ReconnectMorphPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        ctx.subscribe(RECONNECT_TOPIC);
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        match event.target.as_str() {
            "to_b_auto" => self.label = "B".to_owned(),
            "to_c_auto" => self.label = "C".to_owned(),
            _ => {}
        }
        Ok(())
    }

    async fn info(
        &mut self,
        message: &crate::TopicMessage,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        if message.name == "push_b" {
            self.label = "B".to_owned();
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        crate::Lazy::new(move |sink| {
            let label = self.label.as_str();
            if label != "A" {
                sink.push_asset(crate::ViewAsset::StyleSheet {
                    href: "/counter.css".to_owned(),
                    integrity: None,
                });
            }
            view! { <section><p>{label}</p></section> }.render_to(sink);
        })
    }

    fn styles(&self) -> Vec<crate::Style> {
        if self.label == "C" {
            vec![crate::style!(remote: "/counter.css")]
        } else {
            Vec::new()
        }
    }
}

fn event_msg(mounted: &MountedPage, target: &str, event_id: &str, revision: u64) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        page: mounted.page.clone(),
        connection: mounted.connection.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        event_id: event_id.to_owned(),
        revision,
        kind: ClientKind::Event,
        target: target.to_owned(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: target.to_owned(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        last_applied_seq: None,
    }
}

fn connect_msg(
    mounted: &MountedPage,
    event_id: &str,
    revision: u64,
    last_applied_seq: Option<u32>,
) -> ClientMessage {
    ClientMessage {
        kind: ClientKind::Connect,
        target: "connect".to_owned(),
        calls: Vec::new(),
        last_applied_seq,
        ..event_msg(mounted, "connect", event_id, revision)
    }
}

#[tokio::test]
async fn dropped_pushed_morph_forces_full_morph_on_reconnect_for_none_and_zero_seq() {
    for last_seq in [None, Some(0)] {
        let rt = LivecellRuntime::default();
        rt.page("/s", || ReconnectMorphPage::new("A")).unwrap();
        let viewer = Viewer::anonymous();
        let mounted = rt.mount("/s", None, viewer.clone()).await.unwrap();
        assert!(mounted.html.contains("<!--kx:t-->A<!--/kx:t-->"));

        let ConnectOutcome::Attached(mut c0) = rt
            .connect(connect_msg(&mounted, "c0", mounted.revision, None), &viewer)
            .await
            .unwrap()
        else {
            panic!("expected Attached");
        };
        assert!(c0.response.effects.is_empty());

        // 推送 Morph B，在传输层丢弃后断开重连
        rt.publish(RECONNECT_TOPIC, "push_b", json!({}))
            .await
            .unwrap();
        let push = c0.receiver.recv().await.unwrap();
        let dropped = rt
            .push_response(&c0.session, &c0.page, &viewer, &push)
            .await
            .unwrap();
        assert!(matches!(
            &dropped.effects[..],
            [Effect::Morph { html, .. }] if html.contains("<!--kx:t-->B<!--/kx:t-->")
        ));
        rt.disconnect(&c0.session, &c0.page);
        drop(c0);

        let ConnectOutcome::Attached(c1) = rt
            .connect(
                connect_msg(&mounted, "c1", mounted.revision, last_seq),
                &viewer,
            )
            .await
            .unwrap()
        else {
            panic!("expected Attached");
        };
        assert!(
            matches!(
                &c1.response.effects[..],
                [Effect::Morph { html, .. }] if html.contains("<!--kx:t-->B<!--/kx:t-->")
            ),
            "last_applied_seq={last_seq:?} must resync Morph B, got {:?}",
            c1.response.effects
        );

        // 重连已把页面对齐到 B，后续空变更不会基于旧 A 静默丢失 B
        let noop = rt
            .handle(
                event_msg(&mounted, "to_b_auto", "e1", mounted.revision),
                &viewer,
            )
            .await
            .unwrap();
        assert!(matches!(
            &noop.effects[..],
            [Effect::Patch { frame, .. }] if frame.base_seq == 0 && frame.next_seq == 1 && frame.ops.is_empty()
        ));

        // 后续真实更新在 B 基线上产出精确增量 SetText("C")
        let update = rt
            .handle(
                event_msg(&mounted, "to_c_auto", "e2", noop.revision),
                &viewer,
            )
            .await
            .unwrap();
        assert!(matches!(
            &update.effects[..],
            [Effect::Patch { frame, .. }]
                if frame.base_seq == 1
                    && frame.next_seq == 2
                    && frame.ops == vec![PatchOp::SetText { slot: 0, text: "C".into() }]
        ));
    }
}

#[tokio::test]
async fn delivered_pushed_morph_keeps_patch_seq_continuous_and_blocks_stale_replay() {
    let rt = LivecellRuntime::default();
    rt.page("/s2", || ReconnectMorphPage::new("A")).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = rt.mount("/s2", None, viewer.clone()).await.unwrap();

    let ConnectOutcome::Attached(mut c0) = rt
        .connect(connect_msg(&mounted, "c0", mounted.revision, None), &viewer)
        .await
        .unwrap()
    else {
        panic!("expected Attached");
    };

    // 推送 Morph B 送达后，不重连直接发事件，base_seq 仍从 0 连续推进到 1
    rt.publish(RECONNECT_TOPIC, "push_b", json!({}))
        .await
        .unwrap();
    let push = c0.receiver.recv().await.unwrap();
    let delivered = rt
        .push_response(&c0.session, &c0.page, &viewer, &push)
        .await
        .unwrap();
    assert!(matches!(
        &delivered.effects[..],
        [Effect::Morph { html, .. }] if html.contains("<!--kx:t-->B<!--/kx:t-->")
    ));

    let next = rt
        .handle(
            event_msg(&mounted, "to_c_auto", "e1", mounted.revision),
            &viewer,
        )
        .await
        .unwrap();
    assert!(matches!(
        &next.effects[..],
        [Effect::Patch { frame, .. }]
            if frame.base_seq == 0
                && frame.next_seq == 1
                && frame.ops == vec![PatchOp::SetText { slot: 0, text: "C".into() }]
    ));

    // 若另一端错过 Morph B，以 last_applied_seq = Some(0) 重连不能只重放 0->1，必须 FullSync
    let ConnectOutcome::Attached(stale) = rt
        .connect(
            connect_msg(&mounted, "c-stale", next.revision, Some(0)),
            &viewer,
        )
        .await
        .unwrap()
    else {
        panic!("expected Attached");
    };
    assert!(
        matches!(
            &stale.response.effects[..],
            [Effect::Patch { frame, .. }]
                if frame.base_seq == 0
                    && frame.next_seq == 1
                    && matches!(&frame.ops[..], [PatchOp::FullSync { html }] if html.contains("<!--kx:t-->C<!--/kx:t-->"))
        ),
        "stale client behind morph barrier must get FullSync, got {:?}",
        stale.response.effects
    );

    // 已跨过 Morph 屏障的客户端以 Some(1) 重连无需补发
    let ConnectOutcome::Attached(fresh) = rt
        .connect(
            connect_msg(&mounted, "c-fresh", next.revision, Some(1)),
            &viewer,
        )
        .await
        .unwrap()
    else {
        panic!("expected Attached");
    };
    assert!(fresh.response.effects.is_empty());
}

#[tokio::test]
async fn reconnect_replays_dependencies_once_and_counts_them_in_the_history_budget() {
    for budget in [4096, 220] {
        let rt = LivecellRuntime::with_limits(LivecellLimits {
            max_patch_history_bytes: budget,
            max_assets_per_response: 1,
            ..LivecellLimits::default()
        })
        .unwrap();
        rt.page("/room", || ReconnectMorphPage::new("A")).unwrap();
        let viewer = Viewer::anonymous();
        let mounted = rt.mount("/room", None, viewer.clone()).await.unwrap();
        let mut frame_bytes = 0;
        for (revision, target) in [(0, "to_b_auto"), (1, "to_c_auto")] {
            let response = rt
                .handle(event_msg(&mounted, target, target, revision), &viewer)
                .await
                .unwrap();
            assert!(response.error.is_none(), "{response:?}");
            assert_eq!(response.assets.len(), 1);
            let [Effect::Patch { frame, .. }] = &response.effects[..] else {
                panic!("应为增量补丁");
            };
            frame_bytes += frame.to_json_bytes().unwrap().len();
        }
        assert!(frame_bytes <= budget);
        let ConnectOutcome::Attached(socket) = rt
            .connect(connect_msg(&mounted, "resume", 2, Some(0)), &viewer)
            .await
            .unwrap()
        else {
            panic!("应能恢复连接");
        };
        assert_eq!(socket.response.assets.len(), 1);
        assert_eq!(socket.response.assets[0].key(), "style:remote:/counter.css");
        if budget == 4096 {
            assert_eq!(socket.response.effects.len(), 2);
        } else {
            assert!(
                matches!(&socket.response.effects[..], [Effect::Patch {frame, ..}]
                if matches!(&frame.ops[..], [PatchOp::FullSync { .. }]))
            );
        }
    }
}
