use super::connection::connect_attached;
use super::*;
use crate::elements::{HtmlDiv, ToHtml};
use crate::{
    AssetDescriptor, AssetDescriptorSource, ComponentCall, ComponentFuture, Html,
    NotificationRenderer, ScriptOrder,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

struct PatchPage {
    renders: Arc<AtomicUsize>,
}

impl LiveComponent for PatchPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:patches");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            let region = HtmlDiv::new()
                .id("lc-region")
                .data("livecell-id", "region")
                .child(Html::text("patched"))
                .to_html()
                .style(crate::style!(file: "tests/fixtures/plugin.css"));
            context.patch("region", region);
            if event.target == "invalid" {
                context.invalidate("name", "invalid");
            }
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        self.renders.fetch_add(1, Ordering::AcqRel);
        HtmlDiv::new()
            .id("lc-region")
            .data("livecell-id", "region")
            .child(Html::text("full"))
            .to_html()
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
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/patch", None, viewer.clone()).await.unwrap();
    assert_eq!(renders.load(Ordering::Acquire), 1);

    let patched = runtime
        .handle(command(&mounted, "patch", "patch-1", 0), &viewer)
        .await
        .unwrap();
    assert_eq!(renders.load(Ordering::Acquire), 1);
    assert!(
        matches!(&patched.effects[..], [Effect::Morph { target, html }] if target == "region" && html.contains("patched"))
    );
    assert_eq!(patched.assets.len(), 1);
    assert_file_asset_is_registered(&runtime, &patched.assets[0]);

    let invalid = runtime
        .handle(command(&mounted, "invalid", "invalid-1", 1), &viewer)
        .await
        .unwrap();
    assert_eq!(renders.load(Ordering::Acquire), 2);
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
    runtime.notification_renderer(NotificationRenderer::new(|_| {
        Html::text("custom notification").style(crate::style!(file: "tests/fixtures/plugin.css"))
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

    runtime.notify(&mounted.session, "info", "saved").unwrap();
    let notification = connected.receiver.recv().await.unwrap();
    let response = runtime
        .push_response(&connected.session, &connected.page, &viewer, &notification)
        .await
        .unwrap();
    assert_eq!(response.assets.len(), 1);
    assert_file_asset_is_registered(&runtime, &response.assets[0]);

    runtime
        .realtime(
            "public:patches",
            "region",
            HtmlDiv::new()
                .id("lc-region")
                .data("livecell-id", "region")
                .child(Html::text("realtime"))
                .to_html()
                .script(crate::script!(inline: "window.livecellRegion = true")),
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
            source: AssetDescriptorSource::Inline { content },
            order: ScriptOrder::Application,
            ..
        }] if *content == "window.livecellRegion = true"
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
    }
}

fn connect_command(mounted: &MountedPage, event_id: &str) -> ClientMessage {
    let mut message = command(mounted, "connect", event_id, mounted.revision);
    message.kind = ClientKind::Connect;
    message.calls.clear();
    message
}

fn assert_file_asset_is_registered(runtime: &LivecellRuntime, asset: &AssetDescriptor) {
    let AssetDescriptor::Style {
        source: AssetDescriptorSource::File { url },
        ..
    } = asset
    else {
        panic!("expected file style asset");
    };
    assert!(runtime
        .asset(url.strip_prefix("assets/").unwrap())
        .is_some());
}
