use super::connection::connect_attached;
use super::*;
use crate::{
    AssetDescriptor, AssetDescriptorSource, ComponentCall, Lazy, NotificationRenderer, RenderSink,
    ScriptOrder, ViewAsset,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

struct PatchPage {
    renders: Arc<AtomicUsize>,
}

impl LiveComponent for PatchPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        ctx.subscribe("public:patches");
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        ctx.patch(
            "region",
            Lazy(|sink: &mut RenderSink<'_>| {
                sink.push_asset(ViewAsset::StyleSheet {
                    href: "https://example.test/plugin.css".to_owned(),
                    integrity: None,
                });
                sink.buf
                    .push_static("<div id=\"lc-region\" data-livecell-id=\"region\">patched</div>");
            }),
        );
        if event.target == "invalid" {
            ctx.add_error("name", "invalid");
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        self.renders.fetch_add(1, Ordering::AcqRel);
        sink.buf
            .push_static("<div id=\"lc-region\" data-livecell-id=\"region\">full</div>");
    }
}

#[tokio::test]
async fn explicit_patch_skips_full_render_but_validation_forces_authoritative_page() {
    let runtime = LivecellRuntime::default();
    let renders = Arc::new(AtomicUsize::new(0));
    runtime
        .page("/patch", {
            let renders = renders.clone();
            move || PatchPage {
                renders: renders.clone(),
            }
        })
        .unwrap();
    // 注册时为收集 procedure 名字渲染过一次探测实例，下面只数挂载之后的渲染。
    let probed = renders.load(Ordering::Acquire);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/patch", None, viewer.clone()).await.unwrap();
    assert_eq!(renders.load(Ordering::Acquire), probed + 1);

    let patched = runtime
        .handle(command(&mounted, "patch", "patch-1", 0), &viewer)
        .await
        .unwrap();
    assert_eq!(renders.load(Ordering::Acquire), probed + 1);
    assert!(
        matches!(&patched.effects[..], [Effect::Morph { target, html }] if target == "region" && html.contains("patched"))
    );
    assert_eq!(patched.assets.len(), 1);
    assert!(matches!(
        &patched.assets[0],
        AssetDescriptor::Style {
            source: AssetDescriptorSource::Remote { url },
            ..
        } if url == "https://example.test/plugin.css"
    ));

    let invalid = runtime
        .handle(command(&mounted, "invalid", "invalid-1", 1), &viewer)
        .await
        .unwrap();
    assert_eq!(renders.load(Ordering::Acquire), probed + 2);
    assert!(
        matches!(&invalid.effects[0], Effect::Morph { target, html } if target == &mounted.page && html.contains("full"))
    );
    assert!(!invalid
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Morph { target, .. } if target == "region")));
}

#[tokio::test]
async fn notification_and_realtime_html_deliver_their_assets() {
    let runtime = LivecellRuntime::default();
    runtime.set_notification_renderer(NotificationRenderer::new(|_, sink| {
        sink.push_asset(ViewAsset::StyleSheet {
            href: "https://example.test/plugin.css".to_owned(),
            integrity: None,
        });
        sink.buf.push_static("custom notification");
    }));
    runtime
        .page("/push", || PatchPage {
            renders: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/push", None, viewer.clone()).await.unwrap();
    let mut connected = connect_attached(
        &runtime,
        connect_command(&mounted, "connect-assets"),
        &viewer,
    )
    .await;

    runtime
        .notify_session(&mounted.session, "info", "saved")
        .unwrap();
    let notification = connected.receiver.recv().await.unwrap();
    let response = runtime
        .push_response(&connected.session, &connected.page, &viewer, &notification)
        .await
        .unwrap();
    assert_eq!(response.assets.len(), 1);
    assert!(matches!(
        &response.assets[0],
        AssetDescriptor::Style {
            source: AssetDescriptorSource::Remote { url },
            ..
        } if url == "https://example.test/plugin.css"
    ));

    runtime
        .realtime(
            "public:patches",
            "region",
            Lazy(|sink: &mut RenderSink<'_>| {
                sink.push_asset(ViewAsset::Script {
                    src: "https://example.test/region.js".to_owned(),
                    defer: true,
                    is_module: false,
                    integrity: None,
                });
                sink.buf.push_static(
                    "<div id=\"lc-region\" data-livecell-id=\"region\">realtime</div>",
                );
            }),
        )
        .await
        .unwrap();
    let realtime = connected.receiver.recv().await.unwrap();
    let response = runtime
        .push_response(&connected.session, &connected.page, &viewer, &realtime)
        .await
        .unwrap();
    assert!(matches!(
        &response.assets[..],
        [AssetDescriptor::Script {
            source: AssetDescriptorSource::Remote { url },
            order: ScriptOrder::Application,
            ..
        }] if url == "https://example.test/region.js"
    ));
}

fn command(mounted: &MountedPage, method: &str, event_id: &str, revision: u64) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Event,
        target: method.to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: method.to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        last_applied_seq: None,
    }
}

fn connect_command(mounted: &MountedPage, event_id: &str) -> ClientMessage {
    let mut message = command(mounted, "connect", event_id, mounted.revision);
    message.kind = ClientKind::Connect;
    message.calls.clear();
    message
}

#[tokio::test]
async fn view_snapshot_emits_incremental_patch_hydrate_manifest_and_reconnect_replay() {
    use crate::{view, BlockSnapshot, ConnectOutcome, PatchOp, RenderSsr, View};

    struct ViewCounter {
        count: u64,
    }

    impl ViewCounter {
        fn build_view(&self) -> impl View {
            let count = self.count;
            view! {
                <section class="counter">
                    <span>{count}</span>
                </section>
            }
        }
    }

    impl LiveComponent for ViewCounter {
        async fn event(
            &mut self,
            event: ComponentEvent,
            _ctx: &mut EventCtx<'_>,
        ) -> crate::LiveResult {
            if event.target == "inc" {
                self.count += 1;
            }
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            self.build_view().render_to(sink);
        }

        fn snapshot(&self, _ctx: RenderCtx<'_>) -> Option<BlockSnapshot> {
            Some(self.build_view().snapshot())
        }
    }

    let limits = LivecellLimits {
        max_patch_history: 2,
        ..LivecellLimits::default()
    };
    let runtime = LivecellRuntime::with_limits(limits).unwrap();
    runtime
        .page("/view-counter", || ViewCounter { count: 0 })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/view-counter", None, viewer.clone())
        .await
        .unwrap();
    assert!(mounted.hydrate.is_some());
    let doc_html = crate::Layout::new()
        .document("Counter", &mounted)
        .to_html()
        .unwrap();
    assert!(
        doc_html.contains("data-kx-hydrate"),
        "expected hydrate manifest in document: {doc_html}"
    );

    // Trigger 3 increments -> emits Effect::Patch with seq 1, 2, 3 (history keeps last 2: seq 2 & 3)
    for step in 0..3u64 {
        let resp = runtime
            .handle(
                command(&mounted, "inc", &format!("inc-{step}"), step),
                &viewer,
            )
            .await
            .unwrap();
        match &resp.effects[0] {
            Effect::Patch { target, frame } => {
                assert_eq!(target, &mounted.page);
                assert_eq!(frame.base_seq, step as u32);
                assert_eq!(frame.next_seq, (step + 1) as u32);
                assert!(
                    frame
                        .ops
                        .iter()
                        .any(|op| matches!(op, PatchOp::SetText { text, .. } if text == &(step + 1).to_string())),
                    "unexpected ops: {:?}",
                    frame.ops
                );
            }
            other => panic!("expected Effect::Patch, got {other:?}"),
        }
    }

    // Reconnect with last_applied_seq = 1 (in-window) -> replays seq 2 and 3
    let mut in_window = connect_command(&mounted, "reconnect-in-window");
    in_window.revision = 3;
    in_window.last_applied_seq = Some(1);
    let ConnectOutcome::Attached(attached) = runtime.connect(in_window, &viewer).await.unwrap()
    else {
        panic!("expected attached");
    };
    assert_eq!(attached.response.effects.len(), 2);
    assert!(matches!(
        &attached.response.effects[0],
        Effect::Patch { frame, .. } if frame.base_seq == 1 && frame.next_seq == 2
    ));
    assert!(matches!(
        &attached.response.effects[1],
        Effect::Patch { frame, .. } if frame.base_seq == 2 && frame.next_seq == 3
    ));

    // Reconnect with last_applied_seq = 0 (evicted) -> falls back to PatchOp::FullSync
    let mut lagged = connect_command(&mounted, "reconnect-lagged");
    lagged.revision = 3;
    lagged.last_applied_seq = Some(0);
    let ConnectOutcome::Attached(attached) = runtime.connect(lagged, &viewer).await.unwrap() else {
        panic!("expected attached");
    };
    assert_eq!(attached.response.effects.len(), 1);
    assert!(matches!(
        &attached.response.effects[0],
        Effect::Patch { frame, .. }
            if frame.base_seq == 0
                && frame.next_seq == 3
                && matches!(
                    &frame.ops[..],
                    [PatchOp::FullSync { html }]
                        if html.contains("<section class=\"counter\">") && html.contains("3")
                )
    ));
}

#[tokio::test]
async fn view_component_without_snapshot_auto_patches_single_field_and_falls_back_on_structural_change(
) {
    use crate::{view, PatchOp, RenderSsr};

    struct AutoNoteForm {
        title: String,
        status: String,
        show_banner: bool,
    }

    impl LiveComponent for AutoNoteForm {
        async fn event(
            &mut self,
            event: ComponentEvent,
            _ctx: &mut EventCtx<'_>,
        ) -> crate::LiveResult {
            match event.target.as_str() {
                "set_title" => {
                    self.title = event.payload["value"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                }
                "toggle_banner" => {
                    self.show_banner = !self.show_banner;
                }
                _ => {}
            }
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            let title = self.title.as_str();
            let status = self.status.as_str();
            let show_banner = self.show_banner;
            let filler = "static-note-layout-chunk-".repeat(800);
            view! {
                <article class="note-form" data-filler=filler>
                    <h1>{title}</h1>
                    <p class="status">{status}</p>
                    @if show_banner {
                        <aside class="banner">"Saved"</aside>
                    }
                </article>
            }
            .render_to(sink);
        }
    }

    let runtime = LivecellRuntime::default();
    runtime
        .page("/notes/auto", || AutoNoteForm {
            title: "Initial Note".into(),
            status: "draft".into(),
            show_banner: false,
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/auto", None, viewer.clone())
        .await
        .unwrap();
    assert!(mounted.html.len() > 20_000, "full HTML should be > 20KB");
    assert!(
        mounted
            .hydrate
            .as_ref()
            .is_some_and(|manifest| manifest.slot_count == 4),
        "expected automatic hydrate manifest with 4 auto-patchable slots (element + 2 text + block), got {:?}",
        mounted.hydrate
    );

    // 1. Single-field text update (with HTML special chars) -> emits tiny Effect::Patch
    let mut rename = command(&mounted, "set_title", "rename-1", 0);
    rename.calls[0].params = vec![serde_json::json!({"value": "Q4 <Roadmap> & \"Notes\""})];
    let patch_resp = runtime.handle(rename, &viewer).await.unwrap();
    let patch_json = serde_json::to_string(&patch_resp).unwrap();
    assert!(
        patch_json.len() < 512,
        "expected tiny incremental patch payload (<512 B vs {} B full HTML), got {} B: {patch_json}",
        mounted.html.len(),
        patch_json.len()
    );
    match &patch_resp.effects[0] {
        Effect::Patch { target, frame } => {
            assert_eq!(target, &mounted.page);
            assert_eq!(frame.base_seq, 0);
            assert_eq!(frame.next_seq, 1);
            assert_eq!(
                frame.ops,
                vec![PatchOp::SetText {
                    slot: 1,
                    text: "Q4 <Roadmap> & \"Notes\"".into(),
                }]
            );
        }
        other => panic!("expected Effect::Patch, got {other:?}"),
    }

    // 2. Conditional branch toggle (@if banner) -> emits targeted ReplaceBlock patch instead of 20KB Morph
    let toggle = command(&mounted, "toggle_banner", "toggle-1", 1);
    let block_resp = runtime.handle(toggle, &viewer).await.unwrap();
    match &block_resp.effects[0] {
        Effect::Patch { target, frame } => {
            assert_eq!(target, &mounted.page);
            assert_eq!(frame.base_seq, 1);
            assert_eq!(frame.next_seq, 2);
            assert_eq!(
                frame.ops,
                vec![PatchOp::ReplaceBlock {
                    slot: 3,
                    html: "<aside class=\"banner\">Saved</aside>".into(),
                }]
            );
        }
        other => panic!("expected Effect::Patch with ReplaceBlock on @if toggle, got {other:?}"),
    }

    // 3. Subsequent single-field update -> resumes Effect::Patch seamlessly (base_seq=2 -> next_seq=3)
    let mut rename2 = command(&mounted, "set_title", "rename-2", 2);
    rename2.calls[0].params = vec![serde_json::json!({"value": "Final Title"})];
    let patch_resp2 = runtime.handle(rename2, &viewer).await.unwrap();
    match &patch_resp2.effects[0] {
        Effect::Patch { target, frame } => {
            assert_eq!(target, &mounted.page);
            assert_eq!(frame.base_seq, 2);
            assert_eq!(frame.next_seq, 3);
            assert_eq!(
                frame.ops,
                vec![PatchOp::SetText {
                    slot: 1,
                    text: "Final Title".into(),
                }]
            );
        }
        other => panic!("expected Effect::Patch after ReplaceBlock, got {other:?}"),
    }
}
