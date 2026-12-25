use super::*;
use crate::{AssetDescriptor, AssetDescriptorSource, ComponentCall, Dispatch};
use serde_json::{Value, json};
use std::time::Duration;

mod support;
use support::*;
mod limits;

#[test]
fn try_new_rejects_every_zero_runtime_budget() {
    let base = LivecellLimits::default();
    let invalid = [
        LivecellLimits {
            max_dedup_events: 0,
            ..base
        },
        LivecellLimits {
            max_processed_bytes: 0,
            ..base
        },
        LivecellLimits {
            max_retired_events: 0,
            ..base
        },
        LivecellLimits {
            max_replay_bytes: 0,
            ..base
        },
        LivecellLimits {
            max_field_store_bytes: 0,
            ..base
        },
        LivecellLimits {
            max_notifications_per_session: 0,
            ..base
        },
        LivecellLimits {
            notification_channel_capacity: 0,
            ..base
        },
        LivecellLimits {
            max_session_push_bytes: 0,
            ..base
        },
        LivecellLimits {
            resume_idle_timeout: Duration::ZERO,
            ..base
        },
        LivecellLimits {
            sweep_interval: Duration::ZERO,
            ..base
        },
    ];
    for config in invalid {
        assert!(config.validate().is_err());
        assert!(LivecellRuntime::with_limits(config).is_err());
    }
    assert!(LivecellRuntime::with_limits(base).is_ok());
}

#[test]
fn response_root_contract_is_enforced() {
    let runtime = LivecellRuntime::default();
    let base = response();
    let invalid = [
        ServerMessage {
            version: PROTOCOL_VERSION + 1,
            ..base.clone()
        },
        ServerMessage {
            page: String::new(),
            ..base.clone()
        },
        ServerMessage {
            connection: Some("connection".to_string()),
            ..base.clone()
        },
        ServerMessage {
            revision: crate::MAX_BROWSER_SAFE_INTEGER + 1,
            ..base.clone()
        },
        ServerMessage {
            error: Some(command_error(0)),
            ..base.clone()
        },
        ServerMessage {
            event_id: Some("event".to_string()),
            error: Some(command_error(crate::MAX_BROWSER_RETURNS + 1)),
            ..base.clone()
        },
    ];
    for candidate in invalid {
        assert!(runtime.encode_response(&candidate).is_err());
    }
    let valid = ServerMessage {
        connection: Some("connection".to_string()),
        csrf: Some("csrf".to_string()),
        revision: crate::MAX_BROWSER_SAFE_INTEGER,
        ..base
    };
    runtime.encode_response(&valid).unwrap();
}

#[test]
fn effect_dispatch_and_asset_contracts_are_enforced() {
    let runtime = LivecellRuntime::default();
    let invalid = [
        with_effect(Effect::Custom {
            kind: "morph".to_string(),
            payload: json!({}),
        }),
        with_effect(Effect::Custom {
            kind: String::new(),
            payload: json!({}),
        }),
        with_effect(Effect::Morph {
            target: String::new(),
            html: String::new(),
        }),
        with_effect(Effect::Redirect {
            url: "javascript:alert(1)".to_string(),
        }),
        with_effect(Effect::Navigate {
            url: "https://example.test/page".to_string(),
        }),
        with_effect(Effect::Event {
            name: String::new(),
            payload: Value::Null,
        }),
        ServerMessage {
            dispatches: vec![Dispatch {
                name: String::new(),
                params: Vec::new(),
                self_only: false,
            }],
            ..response()
        },
        ServerMessage {
            dispatches: vec![Dispatch {
                name: "event".to_string(),
                params: vec![Value::Null; crate::MAX_BROWSER_DISPATCH_PARAMS + 1],
                self_only: false,
            }],
            ..response()
        },
        with_asset(AssetDescriptor::Style {
            key: String::new(),
            source: AssetDescriptorSource::Remote {
                url: "https://example.test/app.css".into(),
            },
        }),
        with_asset(AssetDescriptor::Style {
            key: "unaddressed".to_string(),
            source: AssetDescriptorSource::File {
                url: "assets/app.css".to_string(),
            },
        }),
        with_asset(AssetDescriptor::Style {
            key: "unsafe".to_string(),
            source: AssetDescriptorSource::Remote {
                url: "data:text/css,body{}".into(),
            },
        }),
        with_asset(AssetDescriptor::Style {
            key: "space".to_string(),
            source: AssetDescriptorSource::Remote {
                url: "http://exa mple.test/app.css".into(),
            },
        }),
        with_asset(AssetDescriptor::Style {
            key: "authority".to_string(),
            source: AssetDescriptorSource::Remote {
                url: "http://[".into(),
            },
        }),
        with_asset(AssetDescriptor::Style {
            key: "file".to_string(),
            source: AssetDescriptorSource::File {
                url: "assets/0123456789abcdef/path\nrest.css".to_string(),
            },
        }),
    ];
    for candidate in invalid {
        assert!(runtime.encode_response(&candidate).is_err());
    }

    let valid = ServerMessage {
        assets: vec![asset("https://example.test/app.js")],
        effects: vec![
            Effect::Morph {
                target: "page".to_string(),
                html: "x".repeat(crate::MAX_BROWSER_JSON_STRING_BYTES + 1),
            },
            Effect::Navigate {
                url: "/next?tab=1".to_string(),
            },
            Effect::Custom {
                kind: "chart".to_string(),
                payload: json!({"series": [1, 2, 3]}),
            },
        ],
        ..response()
    };
    runtime.encode_response(&valid).unwrap();
}

#[test]
fn invalid_fallback_keeps_a_valid_partial_morph() {
    let runtime = LivecellRuntime::default();
    let descriptors = vec![asset("https://example.test/patch.js")];
    let response = ServerMessage {
        event_id: Some("event".to_string()),
        assets: descriptors.clone(),
        effects: vec![
            Effect::Morph {
                target: "region".to_string(),
                html: "patched".to_string(),
            },
            Effect::Validation {
                errors: json!({"field": ["invalid"]}),
            },
            Effect::Custom {
                kind: "morph".to_string(),
                payload: json!({}),
            },
        ],
        ..response()
    };
    let (terminal, encoded) = runtime
        .inner
        .finalize_command_response(response, 1)
        .unwrap();
    assert_eq!(runtime.encode_response(&terminal).unwrap(), encoded);
    assert_eq!(terminal.error.as_ref().unwrap().code, "finalization_error");
    assert_eq!(terminal.assets, descriptors);
    assert_eq!(terminal.effects.len(), 2);
    assert!(matches!(
        &terminal.effects[0],
        Effect::Morph { target, html } if target == "region" && html == "patched"
    ));
    assert!(matches!(terminal.effects[1], Effect::Validation { .. }));
}

#[tokio::test]
async fn invalid_patch_output_is_terminal_replayable_and_keeps_the_region_morph() {
    let runtime = LivecellRuntime::default();
    runtime.page("/invalid", || InvalidOutput).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/invalid", None, viewer.clone())
        .await
        .unwrap();
    let request = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "invalid-1".to_string(),
        kind: ClientKind::Event,
        target: "emit".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "emit".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        last_applied_seq: None,
    };
    let terminal = runtime.handle(request.clone(), &viewer).await.unwrap();
    assert_eq!(terminal.revision, 1);
    assert_eq!(terminal.error.as_ref().unwrap().code, "finalization_error");
    assert!(terminal
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Morph { target, html } if target == "region" && html.contains("patched"))));
    assert!(
        !terminal
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Custom { .. }))
    );
    assert_eq!(runtime.handle(request, &viewer).await.unwrap(), terminal);
}

#[tokio::test]
async fn realtime_paths_and_mount_assets_fail_closed() {
    let runtime = LivecellRuntime::default();
    let invalid = Effect::Custom {
        kind: "event".to_string(),
        payload: json!({}),
    };
    assert!(matches!(
        runtime.broadcast_all(invalid.clone()),
        Err(RuntimeError::InvalidResponse(_))
    ));
    assert!(matches!(
        runtime.broadcast("public:test", invalid).await,
        Err(RuntimeError::InvalidResponse(_))
    ));
    runtime.page("/unsafe", || UnsafeAsset).unwrap();
    assert!(matches!(
        runtime.mount("/unsafe", None, Viewer::anonymous()).await,
        Err(MountError::Component(_))
    ));
}
