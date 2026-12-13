use super::*;
use crate::{BlockSnapshot, ComponentCall, ConnectOutcome, PatchOp};
use kxed_view::prelude::*;
use serde_json::json;

const SWITCH_TOPIC: &str = "public:switch-topic";

fn command(mounted: &MountedPage, target: &str, event_id: &str, revision: u64) -> ClientMessage {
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

fn connect_command(mounted: &MountedPage, event_id: &str) -> ClientMessage {
    ClientMessage {
        kind: ClientKind::Connect,
        target: "connect".to_owned(),
        calls: Vec::new(),
        ..command(mounted, "connect", event_id, mounted.revision)
    }
}

struct SwitchableSnapshotPage {
    label: String,
    use_snapshot: bool,
    extra_wrapper: bool,
}

impl SwitchableSnapshotPage {
    fn new(label: &str, use_snapshot: bool) -> Self {
        Self {
            label: label.to_owned(),
            use_snapshot,
            extra_wrapper: false,
        }
    }

    fn build_view(&self) -> impl View + '_ {
        let label = self.label.as_str();
        view! { <section><p>{label}</p></section> }
    }
}

impl LiveComponent for SwitchableSnapshotPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        ctx.subscribe(SWITCH_TOPIC);
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        match event.target.as_str() {
            "to_b_auto" => {
                self.label = "B".to_owned();
                self.use_snapshot = false;
            }
            "to_b_morph" => {
                self.label = "B".to_owned();
                self.use_snapshot = false;
                self.extra_wrapper = true;
            }
            "to_a_snap" => {
                self.label = "A".to_owned();
                self.use_snapshot = true;
                self.extra_wrapper = false;
            }
            "to_c_snap" => {
                self.label = "C".to_owned();
                self.use_snapshot = true;
            }
            "to_d_snap" => {
                self.label = "D".to_owned();
                self.use_snapshot = true;
            }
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
            if self.extra_wrapper {
                let label = self.label.as_str();
                view! { <article><div><p>{label}</p></div></article> }.render_to(sink);
            } else {
                self.build_view().render_to(sink);
            }
        })
    }

    fn snapshot(&self, _ctx: RenderCtx<'_>) -> Option<BlockSnapshot> {
        self.use_snapshot.then(|| self.build_view().snapshot())
    }
}

#[tokio::test]
async fn snapshot_switch_auto_diff_invalidates_baseline_and_rebuilds_on_resume() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/switch", || SwitchableSnapshotPage::new("A", true))
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/switch", None, viewer.clone())
        .await
        .expect("mount");

    // 1) A(snapshot) -> B(auto diff)：跳过快照使旧基线失效
    let r1 = runtime
        .handle(command(&mounted, "to_b_auto", "e1", 0), &viewer)
        .await
        .expect("to_b_auto");
    assert!(matches!(
        &r1.effects[0],
        Effect::Patch { frame, .. } if frame.ops == vec![PatchOp::SetText { slot: 0, text: "B".into() }]
    ));

    // 2) B(auto) -> A(snapshot)：绝不能拿旧快照 A 与 A 比较产出空 ops=[]，必须发完整内容重建基线
    let r2 = runtime
        .handle(command(&mounted, "to_a_snap", "e2", 1), &viewer)
        .await
        .expect("to_a_snap");
    assert!(
        matches!(&r2.effects[0], Effect::Morph { html, .. } if html.contains("<!--kx:t-->A<!--/kx:t-->")),
        "resuming snapshot after auto-diff must emit full Morph, got {:?}",
        r2.effects[0]
    );

    // 3) A(snapshot) -> C(snapshot)：基线重建后恢复增量差分
    let r3 = runtime
        .handle(command(&mounted, "to_c_snap", "e3", 2), &viewer)
        .await
        .expect("to_c_snap");
    assert!(
        matches!(
            &r3.effects[0],
            Effect::Patch { frame, .. } if frame.ops == vec![PatchOp::SetText { slot: 0, text: "C".into() }]
        ),
        "expected incremental Patch after rebuilt baseline, got {:?}",
        r3.effects[0]
    );
}

#[tokio::test]
async fn snapshot_baseline_invalidates_on_morph_fallback_push_and_reconnect() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_patch_history: 1,
        ..LivecellLimits::default()
    })
    .expect("limits");
    runtime
        .page("/switch-matrix", || SwitchableSnapshotPage::new("A", true))
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/switch-matrix", None, viewer.clone())
        .await
        .expect("mount");

    // 场景 1：Morph 回退后切回 A(snapshot)
    let r1 = runtime
        .handle(command(&mounted, "to_b_morph", "m1", 0), &viewer)
        .await
        .expect("to_b_morph");
    assert!(matches!(&r1.effects[0], Effect::Morph { html, .. } if html.contains("B")));

    let r2 = runtime
        .handle(command(&mounted, "to_a_snap", "m2", 1), &viewer)
        .await
        .expect("to_a_snap");
    assert!(matches!(&r2.effects[0], Effect::Morph { html, .. } if html.contains("A")));

    // 场景 2：主题推送更新为 B 后，事件切回 A(snapshot) 必须重建基线而非空 ops=[]
    let mut sub_cmd = connect_command(&mounted, "c0");
    sub_cmd.revision = 2;
    let ConnectOutcome::Attached(mut connected) =
        runtime.connect(sub_cmd, &viewer).await.expect("connect")
    else {
        panic!("expected Attached");
    };
    runtime
        .publish(SWITCH_TOPIC, "push_b", json!({}))
        .await
        .expect("publish");
    let pushed = connected.receiver.recv().await.expect("push received");
    assert!(matches!(
        pushed.effect(),
        Some(Effect::Morph { html, .. }) if html.contains("B")
    ));

    let r3 = runtime
        .handle(command(&mounted, "to_a_snap", "m3", 2), &viewer)
        .await
        .expect("after push to_a_snap");
    assert!(
        matches!(&r3.effects[0], Effect::Morph { html, .. } if html.contains("A")),
        "snapshot after pushed Morph must rebuild baseline, got {:?}",
        r3.effects[0]
    );

    // 场景 3：连续两次快照更新令历史环淘汰，断线重连触发 FullSync，再切快照时必须安全重建基线
    let r4 = runtime
        .handle(command(&mounted, "to_c_snap", "m4", 3), &viewer)
        .await
        .expect("to_c_snap");
    assert!(matches!(&r4.effects[0], Effect::Patch { .. }));
    let r5 = runtime
        .handle(command(&mounted, "to_d_snap", "m5", 4), &viewer)
        .await
        .expect("to_d_snap");
    assert!(matches!(&r5.effects[0], Effect::Patch { .. }));

    let mut lagged = connect_command(&mounted, "c-lagged");
    lagged.revision = 5;
    lagged.last_applied_seq = Some(0);
    let ConnectOutcome::Attached(reconnected) =
        runtime.connect(lagged, &viewer).await.expect("reconnect")
    else {
        panic!("expected Attached");
    };
    assert!(reconnected.response.effects.iter().any(|e| matches!(
        e,
        Effect::Patch { frame, .. }
            if frame.ops.iter().any(|op| matches!(op, PatchOp::FullSync { .. }))
    )));

    let r6 = runtime
        .handle(command(&mounted, "to_d_snap", "m6", 5), &viewer)
        .await
        .expect("after reconnect to_d_snap");
    assert!(
        matches!(&r6.effects[0], Effect::Morph { html, .. } if html.contains("D")),
        "snapshot after reconnect FullSync must rebuild baseline, got {:?}",
        r6.effects[0]
    );
}

struct KeyedSnapshotPage {
    key: String,
    value: String,
}

impl KeyedSnapshotPage {
    fn build_view(&self) -> impl View + '_ {
        let rows = [(self.key.as_str(), self.value.as_str())];
        view! {
            <ul>
                @for (k, v) in rows key=k {
                    <li>{v}</li>
                }
            </ul>
        }
    }
}

impl LiveComponent for KeyedSnapshotPage {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        if event.target == "update" {
            self.value = "B".to_owned();
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        self.build_view()
    }

    fn snapshot(&self, _ctx: RenderCtx<'_>) -> Option<BlockSnapshot> {
        Some(self.build_view().snapshot())
    }
}

#[tokio::test]
async fn snapshot_keyed_list_over_256_bytes_falls_back_to_morph() {
    let runtime = LivecellRuntime::default();
    let viewer = Viewer::anonymous();

    runtime
        .page("/k256", || KeyedSnapshotPage {
            key: "x".repeat(256),
            value: "A".to_owned(),
        })
        .unwrap();
    let m256 = runtime
        .mount("/k256", None, viewer.clone())
        .await
        .expect("mount 256");
    let r256 = runtime
        .handle(command(&m256, "update", "k1", 0), &viewer)
        .await
        .expect("update 256");
    assert!(matches!(&r256.effects[0], Effect::Patch { .. }));
    runtime.encode_response(&r256).expect("encode 256");

    // 257 字节 ASCII 与 257 字节多字节 UTF-8 跨界键：回退安全 Morph，绝不产出客户端拒绝的 Patch 帧
    for (path, key) in [
        ("/k257", "x".repeat(257)),
        ("/kutf8", format!("{}中", "a".repeat(254))),
    ] {
        assert_eq!(key.len(), 257);
        runtime
            .page(path, move || KeyedSnapshotPage {
                key: key.clone(),
                value: "A".to_owned(),
            })
            .unwrap();
        let mounted = runtime
            .mount(path, None, viewer.clone())
            .await
            .expect("mount");
        let resp = runtime
            .handle(command(&mounted, "update", "u1", 0), &viewer)
            .await
            .expect("update");
        let ok = match &resp.effects[0] {
            Effect::Morph { html, .. } => html.contains("B"),
            Effect::Patch { frame, .. } => {
                !frame.ops.is_empty()
                    && frame.ops.iter().all(|op| {
                        matches!(op, kxed_view::wire::PatchOp::ReplaceBlock { html, .. } if html.contains("B"))
                    })
            }
            _ => false,
        };
        assert!(
            ok,
            "{path}: expected Morph/ReplaceBlock fallback, got {:?}",
            resp.effects[0]
        );
        runtime.encode_response(&resp).expect("encode fallback");
    }
}
