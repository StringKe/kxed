use super::*;
use crate::{AssetDescriptor, AssetDescriptorSource, ComponentCall, ScriptOrder};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

mod lifecycle;

#[test]
fn default_limits_fit_the_browser_contract() {
    let config = LivecellLimits::default();
    config.validate().unwrap();
    assert_eq!(config.max_response_bytes, 12 * 1024 * 1024);
    assert_eq!(config.max_html_bytes, 8 * 1024 * 1024);
    assert_eq!(config.max_websocket_chunks, 512);
    assert_eq!(config.max_effects_per_response, 256);
    assert_eq!(config.max_dispatches_per_response, 256);

    let invalid = LivecellLimits {
        max_response_bytes: crate::MAX_BROWSER_RESPONSE_BYTES + 1,
        ..config
    };
    assert!(invalid.validate().is_err());
    for invalid in [
        LivecellLimits {
            max_html_bytes: crate::MAX_BROWSER_HTML_BYTES + 1,
            ..config
        },
        LivecellLimits {
            max_operations_per_message: crate::MAX_BROWSER_OPERATIONS + 1,
            ..config
        },
        LivecellLimits {
            max_returns_per_response: crate::MAX_BROWSER_RETURNS + 1,
            ..config
        },
        LivecellLimits {
            max_effects_per_response: crate::MAX_BROWSER_EFFECTS + 1,
            ..config
        },
        LivecellLimits {
            max_assets_per_response: crate::MAX_BROWSER_ASSETS + 1,
            ..config
        },
        LivecellLimits {
            max_dispatches_per_response: crate::MAX_BROWSER_DISPATCHES + 1,
            ..config
        },
    ] {
        assert!(invalid.validate().is_err());
    }
}

struct SizedPage {
    body: String,
    dropped: Arc<AtomicUsize>,
}

impl LiveComponent for SizedPage {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        match event.target.as_str() {
            "expand" => self.body = "x".repeat(1024),
            "shrink" => self.body = "small".to_string(),
            "navigate" => {
                ctx.notify("info", "n".repeat(5 * 1024));
                ctx.navigate("/large");
            }
            _ => return Err(crate::LiveError::not_found("unknown event")),
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(&self.body);
    }

    async fn drop_component(&mut self) -> crate::LiveResult {
        self.dropped.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

struct AssetHeavy;

impl LiveComponent for AssetHeavy {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("assets");
    }

    fn scripts(&self) -> Vec<crate::Script> {
        vec![
            crate::script!(remote: "https://example.test/one.js"),
            crate::script!(remote: "https://example.test/two.js"),
        ]
    }
}

#[test]
fn response_limits_replace_unsendable_batches_with_a_terminal_error() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_response_bytes: 8 * 1024,
        max_html_bytes: 128,
        max_returns_per_response: 1,
        max_effects_per_response: 1,
        max_assets_per_response: 1,
        max_dispatches_per_response: 1,
        ..LivecellLimits::default()
    })
    .unwrap();
    let base = response();
    let cases = [
        ServerMessage {
            returns: vec![json!(1), json!(2)],
            ..base.clone()
        },
        ServerMessage {
            effects: vec![event_effect("a"), event_effect("b")],
            ..base.clone()
        },
        ServerMessage {
            assets: vec![asset("a"), asset("b")],
            effects: vec![Effect::Morph {
                target: "region".to_owned(),
                html: "<p>needs assets</p>".to_owned(),
            }],
            ..base.clone()
        },
        ServerMessage {
            dispatches: vec![dispatch("a"), dispatch("b")],
            ..base.clone()
        },
        ServerMessage {
            effects: vec![Effect::Morph {
                target: "p".to_string(),
                html: "x".repeat(129),
            }],
            ..base.clone()
        },
        ServerMessage {
            returns: vec![json!("x".repeat(9 * 1024))],
            ..base
        },
    ];
    for candidate in cases {
        let (bounded, encoded) = runtime
            .inner
            .finalize_command_response(candidate, 2)
            .unwrap();
        assert_eq!(bounded.error.as_ref().unwrap().code, "resource_limit");
        assert!(bounded.returns.is_empty());
        assert!(bounded.effects.is_empty());
        assert!(bounded.assets.is_empty());
        assert!(bounded.dispatches.is_empty());
        assert_eq!(runtime.encode_response(&bounded).unwrap(), encoded);
    }
}

#[test]
fn terminal_reply_never_sends_a_morph_without_its_required_assets() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_response_bytes: 8192,
        max_html_bytes: 4096,
        ..LivecellLimits::default()
    })
    .unwrap();
    let assets = (0..40)
        .map(|i| asset(&format!("script-{i}")))
        .collect::<Vec<_>>();
    let effects = vec![
        Effect::Morph {
            target: "region".to_owned(),
            html: "x".repeat(3500),
        },
        Effect::Validation {
            errors: json!({"field": ["invalid"]}),
        },
    ];
    runtime
        .encode_response(&ServerMessage {
            assets: assets.clone(),
            ..response()
        })
        .unwrap();
    runtime
        .encode_response(&ServerMessage {
            effects: effects.clone(),
            ..response()
        })
        .unwrap();
    let (terminal, _) = runtime
        .inner
        .finalize_command_response(
            ServerMessage {
                assets,
                effects,
                ..response()
            },
            1,
        )
        .unwrap();
    assert_eq!(terminal.error.unwrap().code, "resource_limit");
    assert!(terminal.assets.is_empty());
    assert!(matches!(&terminal.effects[..], [Effect::Validation { .. }]));
}

#[tokio::test]
async fn oversized_event_consumes_one_revision_and_replays_the_sendable_error() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_html_bytes: 256,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/sized", || SizedPage {
            body: "small".to_string(),
            dropped: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/sized", None, viewer.clone()).await.unwrap();
    let request = message(&mounted, "expand", 0, "expand-1");
    let rejected = runtime.handle(request.clone(), &viewer).await.unwrap();
    assert_eq!(rejected.revision, 1);
    assert_eq!(rejected.error.as_ref().unwrap().code, "resource_limit");
    assert!(rejected.effects.is_empty());
    assert_eq!(runtime.handle(request, &viewer).await.unwrap(), rejected);

    let recovered = runtime
        .handle(message(&mounted, "shrink", 1, "shrink-1"), &viewer)
        .await
        .unwrap();
    assert_eq!(recovered.revision, 2);
    assert!(matches!(&recovered.effects[0], Effect::Morph { html, .. } if html.contains("small")));
}

fn message(mounted: &MountedPage, method: &str, revision: u64, event_id: &str) -> ClientMessage {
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

fn response() -> ServerMessage {
    ServerMessage {
        version: PROTOCOL_VERSION,
        page: "p".to_string(),
        connection: None,
        csrf: None,
        event_id: Some("e".to_string()),
        revision: 7,
        returns: Vec::new(),
        dispatches: Vec::new(),
        error: None,
        assets: Vec::new(),
        effects: Vec::new(),
    }
}

fn event_effect(name: &str) -> Effect {
    Effect::Event {
        name: name.to_string(),
        payload: json!({}),
    }
}

fn dispatch(name: &str) -> crate::Dispatch {
    crate::Dispatch {
        name: name.to_string(),
        params: Vec::new(),
        self_only: false,
    }
}

fn asset(key: &str) -> AssetDescriptor {
    AssetDescriptor::Script {
        key: key.to_string(),
        source: AssetDescriptorSource::Remote {
            url: "https://example.test/x.js".into(),
        },
        defer: true,
        module: false,
        order: ScriptOrder::Application,
    }
}
