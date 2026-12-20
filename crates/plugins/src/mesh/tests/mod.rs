mod frame_limit;
mod invariants;
mod peer_acl;
mod property;
#[cfg(all(feature = "mesh", feature = "security"))]
mod security_interop;
mod wan;

use crate::mesh::auth::{build_hello, capabilities_for_e2e_mode, negotiate_e2e, verify_hello};
use crate::mesh::config::{
    MeshConfig, MeshDialMode, MeshE2eMode, MeshPeerConfig, MeshTlsConfig, DEFAULT_MAX_FRAME_BYTES,
    MAX_INSTANCE_ID_BYTES, MAX_PEER_CONNECTIONS, MAX_PEER_TOTAL_CONNECTIONS,
};
use crate::mesh::error::MeshError;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::listener::bind_and_spawn_listener;
use crate::mesh::protocol::{
    decode_frame, encode_frame, HelloRejectCode, MeshFrame, CAP_E2E_REQUIRED, CAP_E2E_SUPPORTED,
    MESH_PROTOCOL_VERSION,
};
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::{run_session, SessionContext};
use crate::mesh::transport::dial_outbound;
use crate::mesh::types::MeshDirection;
use kxed_core::plugin::AppState;
use kxed_core::{
    AppCtx, AppErr, CallFailure, ConfigSection, FailureClass, SecretString, StatusCode,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const PSK_PRIMARY: &str = "0123456789abcdef0123456789abcdef";
const PSK_PREVIOUS: &str = "fedcba9876543210fedcba9876543210";
const PSK_WRONG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn config_validation_enforces_psk_and_limits() {
    let mut cfg = MeshConfig::default();
    assert!(cfg.validate().is_ok(), "disabled default config is valid");

    cfg.enabled = true;
    assert!(
        cfg.validate().is_err(),
        "enabled mesh without bind or peers must fail"
    );

    cfg.bind = Some("   ".to_owned());
    assert!(
        cfg.validate().is_err(),
        "whitespace-only bind without peers must fail"
    );

    cfg.bind = Some("not-a-socket-addr".to_owned());
    assert!(cfg.validate().is_err(), "invalid bind address must fail");

    cfg.bind = Some("127.0.0.1:0".to_owned());
    assert!(cfg.validate().is_err(), "missing psk must fail");

    cfg.psk = Some(SecretString::from("too-short".to_owned()));
    assert!(cfg.validate().is_err(), "short psk must fail");

    cfg.psk = Some(SecretString::from(PSK_PRIMARY.to_owned()));
    assert!(cfg.validate().is_ok());

    for bad_path in ["/", "_mesh/v1", "/_mesh/v1/", "/_mesh/../ws", "/%5fmesh/v1"] {
        cfg.path = bad_path.to_owned();
        assert!(
            cfg.validate().is_err(),
            "invalid mesh.path `{bad_path}` must fail"
        );
    }
    cfg.path = "/_mesh/v1".to_owned();

    cfg.previous_psks = vec![SecretString::from("short".to_owned())];
    assert!(cfg.validate().is_err(), "short previous_psk must fail");

    cfg.previous_psks = vec![SecretString::from(PSK_PREVIOUS.to_owned())];
    cfg.peers.insert(
        "billing".to_owned(),
        MeshPeerConfig::new(vec!["http://127.0.0.1:8080/_mesh/v1".to_owned()]),
    );
    assert!(cfg.validate().is_err(), "non-ws peer url must fail");

    cfg.peers.insert(
        "billing".to_owned(),
        MeshPeerConfig::new(vec!["ws://127.0.0.1:8080/_mesh/v1".to_owned()]),
    );
    assert!(cfg.validate().is_ok());

    // 仅配出站 peers、不配 bind 也合法。
    cfg.bind = None;
    assert!(cfg.validate().is_ok());

    cfg.enabled = false;
    cfg.psk = None;
    assert!(cfg.validate().is_ok(), "disabled mesh skips psk check");
}

#[test]
fn config_validation_enforces_tls_instance_id_and_all_mode_connection_budget() {
    let mut cfg = MeshConfig {
        enabled: true,
        bind: Some("127.0.0.1:19000".to_owned()),
        psk: Some(SecretString::from(PSK_PRIMARY.to_owned())),
        require_tls: true,
        ..MeshConfig::default()
    };

    // require_tls + bind 要求 tls.enabled = true 且 cert_path/key_path 非空。
    assert!(
        cfg.validate().is_err(),
        "require_tls + bind without tls.enabled must fail"
    );

    cfg.tls = MeshTlsConfig {
        enabled: true,
        cert_path: None,
        key_path: Some(PathBuf::from("/tmp/mesh.key")),
    };
    assert!(
        cfg.validate().is_err(),
        "tls.enabled without cert_path must fail"
    );

    cfg.tls.cert_path = Some(PathBuf::from("/tmp/mesh.crt"));
    cfg.tls.key_path = Some(PathBuf::from("   "));
    assert!(
        cfg.validate().is_err(),
        "tls.enabled with blank key_path must fail"
    );

    cfg.tls.key_path = Some(PathBuf::from("/tmp/mesh.key"));
    assert!(cfg.validate().is_ok());

    // 仅出站（无 bind）时，require_tls 仅校验 peers 为 wss://，不要求开启服务端 tls.enabled。
    let mut outbound_only = MeshConfig {
        enabled: true,
        psk: Some(SecretString::from(PSK_PRIMARY.to_owned())),
        require_tls: true,
        ..MeshConfig::default()
    };
    outbound_only.peers.insert(
        "hub".to_owned(),
        MeshPeerConfig::new(vec!["wss://hub.internal:19000/_mesh/v1".to_owned()]),
    );
    assert!(outbound_only.validate().is_ok());

    // instance_id 长度与字符集校验。
    cfg.instance_id = Some("node-01_alloc-a1b2c3".to_owned());
    assert!(cfg.validate().is_ok());
    cfg.instance_id = Some("a".repeat(MAX_INSTANCE_ID_BYTES));
    assert!(cfg.validate().is_ok());
    cfg.instance_id = Some("a".repeat(MAX_INSTANCE_ID_BYTES + 1));
    assert!(cfg.validate().is_err(), "instance_id > 128 bytes must fail");

    for bad_id in [
        "node 1",
        "node\t1",
        "node\x01",
        "节点-1",
        "node\"1",
        "node'1",
        "${NOMAD_SHORT_ALLOC_ID}",
    ] {
        cfg.instance_id = Some(bad_id.to_owned());
        assert!(
            cfg.validate().is_err(),
            "invalid instance_id `{bad_id}` must fail"
        );
    }
    cfg.instance_id = Some("   ".to_owned());
    assert!(
        cfg.validate().is_ok(),
        "blank instance_id falls back to UUID"
    );
    cfg.instance_id = None;

    // dns_refresh_interval 不能为零。
    cfg.dns_refresh_interval = Duration::ZERO;
    assert!(cfg.validate().is_err());
    cfg.dns_refresh_interval = Duration::from_secs(30);

    // All 模式静态 urls.len() * connections 不得超过 MAX_PEER_TOTAL_CONNECTIONS (64)。
    let urls_4: Vec<String> = (1..=4)
        .map(|i| format!("wss://10.0.0.{i}:19000/_mesh/v1"))
        .collect();
    let urls_5: Vec<String> = (1..=5)
        .map(|i| format!("wss://10.0.0.{i}:19000/_mesh/v1"))
        .collect();
    assert_eq!(4 * MAX_PEER_CONNECTIONS, MAX_PEER_TOTAL_CONNECTIONS);
    cfg.peers.insert(
        "oracle".to_owned(),
        MeshPeerConfig::new(urls_4)
            .with_connections(MAX_PEER_CONNECTIONS)
            .with_dial_mode(MeshDialMode::All),
    );
    assert!(cfg.validate().is_ok(), "4 * 16 == 64 must pass");

    cfg.peers.insert(
        "oracle".to_owned(),
        MeshPeerConfig::new(urls_5.clone())
            .with_connections(13)
            .with_dial_mode(MeshDialMode::All),
    );
    assert!(
        cfg.validate().is_err(),
        "5 * 13 == 65 must fail in All mode"
    );

    cfg.peers.insert(
        "oracle".to_owned(),
        MeshPeerConfig::new(urls_5)
            .with_connections(MAX_PEER_CONNECTIONS)
            .with_dial_mode(MeshDialMode::Failover),
    );
    assert!(
        cfg.validate().is_ok(),
        "Failover mode does not multiply urls * connections"
    );
}

#[test]
fn hello_auth_supports_rotation_and_rejects_wrong_psk_or_allowlist() {
    let primary = SecretString::from(PSK_PRIMARY.to_owned());
    let previous = SecretString::from(PSK_PREVIOUS.to_owned());
    let wrong = SecretString::from(PSK_WRONG.to_owned());
    let caps = capabilities_for_e2e_mode(MeshE2eMode::Preferred);

    let hello_primary = build_hello("orders", "inst-1", [1u8; 16], Some(1), 1, caps, &primary);
    assert!(verify_hello(&hello_primary, &[&primary], &[]).is_ok());
    assert!(verify_hello(&hello_primary, &[&primary], &["orders".to_owned()]).is_ok());

    let hello_prev = build_hello("orders", "inst-2", [2u8; 16], Some(2), 1, caps, &previous);
    assert!(verify_hello(&hello_prev, &[&primary, &previous], &[]).is_ok());
    assert!(matches!(
        verify_hello(&hello_prev, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let hello_wrong = build_hello("orders", "inst-3", [3u8; 16], None, 0, caps, &wrong);
    assert!(matches!(
        verify_hello(&hello_wrong, &[&primary, &previous], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    assert!(matches!(
        verify_hello(&hello_primary, &[&primary], &["billing".to_owned()]),
        Err((HelloRejectCode::PeerNotAllowed, MeshError::PeerNotAllowed { peer })) if peer == "orders"
    ));

    let mut bad_version = hello_primary.clone();
    bad_version.protocol_version = MESH_PROTOCOL_VERSION + 1;
    assert!(matches!(
        verify_hello(&bad_version, &[&primary], &[]),
        Err((
            HelloRejectCode::ProtocolMismatch,
            MeshError::AuthFailed { .. }
        ))
    ));
}

#[test]
fn hello_v2_mac_rejects_tampering_on_every_field() {
    let primary = SecretString::from(PSK_PRIMARY.to_owned());
    let caps = capabilities_for_e2e_mode(MeshE2eMode::Required);
    let base = build_hello("orders", "inst-1", [0x42u8; 16], Some(3), 7, caps, &primary);
    assert!(verify_hello(&base, &[&primary], &[]).is_ok());

    let mut tampered_slug = base.clone();
    tampered_slug.app_slug = "billing".to_owned();
    assert!(matches!(
        verify_hello(&tampered_slug, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_inst = base.clone();
    tampered_inst.instance_id = "inst-2".to_owned();
    assert!(matches!(
        verify_hello(&tampered_inst, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_boot = base.clone();
    tampered_boot.boot_id[0] ^= 0x01;
    assert!(matches!(
        verify_hello(&tampered_boot, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_slot_val = base.clone();
    tampered_slot_val.dial_slot = Some(4);
    assert!(matches!(
        verify_hello(&tampered_slot_val, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_slot_none = base.clone();
    tampered_slot_none.dial_slot = None;
    assert!(matches!(
        verify_hello(&tampered_slot_none, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let none_slot = build_hello("orders", "inst-1", [0x42u8; 16], None, 0, caps, &primary);
    let mut tampered_none_to_some = none_slot.clone();
    tampered_none_to_some.dial_slot = Some(0);
    assert!(matches!(
        verify_hello(&tampered_none_to_some, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_epoch = base.clone();
    tampered_epoch.conn_epoch = 8;
    assert!(matches!(
        verify_hello(&tampered_epoch, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_caps = base.clone();
    tampered_caps.capabilities ^= CAP_E2E_REQUIRED;
    assert!(matches!(
        verify_hello(&tampered_caps, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_ts = base.clone();
    tampered_ts.timestamp_ms = tampered_ts.timestamp_ms.saturating_add(1);
    assert!(matches!(
        verify_hello(&tampered_ts, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_nonce = base.clone();
    tampered_nonce.nonce[15] ^= 0x80;
    assert!(matches!(
        verify_hello(&tampered_nonce, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));

    let mut tampered_mac = base.clone();
    tampered_mac.mac[0] ^= 0xFF;
    assert!(matches!(
        verify_hello(&tampered_mac, &[&primary], &[]),
        Err((HelloRejectCode::AuthFailed, MeshError::AuthFailed { .. }))
    ));
}

#[test]
fn e2e_negotiation_three_state_matrix_and_per_peer_override() {
    use MeshE2eMode::{Off, Preferred, Required};

    let matrix = [
        (Off, Off, Ok(false)),
        (Off, Preferred, Ok(false)),
        (Off, Required, Err(())),
        (Preferred, Off, Ok(false)),
        (Preferred, Preferred, Ok(true)),
        (Preferred, Required, Ok(true)),
        (Required, Off, Err(())),
        (Required, Preferred, Ok(true)),
        (Required, Required, Ok(true)),
    ];

    for (local, peer, expected) in matrix {
        let peer_caps = capabilities_for_e2e_mode(peer);
        let actual = negotiate_e2e(local, peer_caps);
        match expected {
            Ok(want_e2e) => assert_eq!(
                actual.expect("compatible modes must negotiate"),
                want_e2e,
                "local={local:?}, peer={peer:?}"
            ),
            Err(()) => assert!(
                matches!(actual, Err(MeshError::AuthFailed { .. })),
                "local={local:?}, peer={peer:?} must fail closed, got {actual:?}"
            ),
        }
    }

    // 对端仅置 CAP_E2E_REQUIRED 未置 CAP_E2E_SUPPORTED 属于非法能力组合，一律拒绝。
    for local in [Off, Preferred, Required] {
        assert!(matches!(
            negotiate_e2e(local, CAP_E2E_REQUIRED),
            Err(MeshError::AuthFailed { .. })
        ));
    }

    // per-peer 覆盖优先于全局 mesh.e2e_mode。
    let cfg = MeshConfig {
        e2e_mode: Required,
        ..MeshConfig::default()
    };
    assert_eq!(cfg.effective_e2e_mode(None), Required);
    let inherited = MeshPeerConfig::new(vec!["ws://127.0.0.1:9000/_mesh/v1".to_owned()]);
    assert_eq!(cfg.effective_e2e_mode(Some(&inherited)), Required);
    let override_off = inherited.clone().with_e2e_mode(Off);
    assert_eq!(cfg.effective_e2e_mode(Some(&override_off)), Off);
    let override_pref = inherited.with_e2e_mode(Preferred);
    assert_eq!(cfg.effective_e2e_mode(Some(&override_pref)), Preferred);
    assert_eq!(capabilities_for_e2e_mode(Off), 0);
    assert_eq!(capabilities_for_e2e_mode(Preferred), CAP_E2E_SUPPORTED);
    assert_eq!(
        capabilities_for_e2e_mode(Required),
        CAP_E2E_SUPPORTED | CAP_E2E_REQUIRED
    );
}

#[tokio::test]
async fn handshake_required_vs_off_returns_capability_mismatch_and_honors_per_peer_override() {
    let psk = SecretString::from(PSK_PRIMARY.to_owned());

    // 1. 服务端 Required、客户端 Off -> 服务端返回 HelloReject { code: CapabilityMismatch }。
    // 2. 服务端 Off、客户端 Required -> 服务端返回 HelloReject { code: CapabilityMismatch }。
    for (server_mode, client_mode) in [
        (MeshE2eMode::Required, MeshE2eMode::Off),
        (MeshE2eMode::Off, MeshE2eMode::Required),
    ] {
        let server_cfg = Arc::new(MeshConfig {
            enabled: true,
            bind: Some("127.0.0.1:0".to_owned()),
            psk: Some(psk.clone()),
            e2e_mode: server_mode,
            ..MeshConfig::default()
        });
        let accept_stop = CancellationToken::new();
        let session_stop = CancellationToken::new();
        let handle = bind_and_spawn_listener(
            "127.0.0.1:0".parse().unwrap(),
            Arc::clone(&server_cfg),
            None,
            "hub".to_owned(),
            "hub-1".to_owned(),
            [1u8; 16],
            Arc::new(MeshHandlers::default()),
            Arc::new(MeshRegistry::new()),
            AppCtx::new(AppState::default()),
            accept_stop.clone(),
            session_stop.clone(),
        )
        .await
        .expect("bind listener");

        let url = format!("ws://{}/_mesh/v1", handle.bound_addr);
        let (mut reader, mut writer) =
            dial_outbound(&url, Duration::from_secs(5), DEFAULT_MAX_FRAME_BYTES, None)
                .await
                .expect("dial listener");
        let client_hello = build_hello(
            "spoke",
            "spoke-1",
            [2u8; 16],
            Some(1),
            1,
            capabilities_for_e2e_mode(client_mode),
            &psk,
        );
        writer
            .send_binary(
                encode_frame(&MeshFrame::Hello(client_hello), DEFAULT_MAX_FRAME_BYTES).unwrap(),
            )
            .await
            .unwrap();

        let mut saw_capability_mismatch = false;
        while let Some(raw) = tokio::time::timeout(Duration::from_secs(3), reader.recv_binary())
            .await
            .expect("recv before timeout")
            .expect("recv frame")
        {
            match decode_frame(&raw, DEFAULT_MAX_FRAME_BYTES).unwrap() {
                MeshFrame::Hello(_) => continue,
                MeshFrame::HelloReject { code, .. } => {
                    assert_eq!(
                        code,
                        HelloRejectCode::CapabilityMismatch,
                        "server={server_mode:?}, client={client_mode:?}"
                    );
                    saw_capability_mismatch = true;
                    break;
                }
                other => panic!("unexpected frame: {other:?}"),
            }
        }
        assert!(
            saw_capability_mismatch,
            "server={server_mode:?}, client={client_mode:?} must yield CapabilityMismatch"
        );

        accept_stop.cancel();
        session_stop.cancel();
        handle.shutdown(Duration::from_secs(1)).await;
    }

    // 3. 全局 Required 但对端 per-peer 覆盖为 Off，与对端 Off 正常完成明文握手并注册会话。
    let server_registry = Arc::new(MeshRegistry::new());
    let server_cfg = Arc::new(MeshConfig {
        enabled: true,
        bind: Some("127.0.0.1:0".to_owned()),
        psk: Some(psk.clone()),
        e2e_mode: MeshE2eMode::Off,
        ..MeshConfig::default()
    });
    let accept_stop = CancellationToken::new();
    let session_stop = CancellationToken::new();
    let handle = bind_and_spawn_listener(
        "127.0.0.1:0".parse().unwrap(),
        Arc::clone(&server_cfg),
        None,
        "legacy".to_owned(),
        "legacy-1".to_owned(),
        [3u8; 16],
        Arc::new(MeshHandlers::default()),
        Arc::clone(&server_registry),
        AppCtx::new(AppState::default()),
        accept_stop.clone(),
        session_stop.clone(),
    )
    .await
    .expect("bind legacy listener");

    let url = format!("ws://{}/_mesh/v1", handle.bound_addr);
    let peer_cfg = MeshPeerConfig::new(vec![url.clone()]).with_e2e_mode(MeshE2eMode::Off);
    let mut client_cfg = MeshConfig {
        enabled: true,
        psk: Some(psk),
        e2e_mode: MeshE2eMode::Required,
        ..MeshConfig::default()
    };
    client_cfg
        .peers
        .insert("legacy".to_owned(), peer_cfg.clone());
    let effective = client_cfg.effective_e2e_mode(Some(&peer_cfg));
    assert_eq!(effective, MeshE2eMode::Off);

    let (reader, writer) =
        dial_outbound(&url, Duration::from_secs(5), DEFAULT_MAX_FRAME_BYTES, None)
            .await
            .expect("dial legacy");
    let client_registry = Arc::new(MeshRegistry::new());
    let client_stop = CancellationToken::new();
    let ctx = SessionContext {
        local_slug: "modern".to_owned(),
        local_instance_id: "modern-1".to_owned(),
        local_boot_id: [4u8; 16],
        dial_slot: Some(1),
        conn_epoch: 1,
        expected_peer_slug: Some("legacy".to_owned()),
        effective_e2e_mode: effective,
        peer_drain_notify: None,
        config: Arc::new(client_cfg),
        handlers: Arc::new(MeshHandlers::default()),
        registry: Arc::clone(&client_registry),
        app_ctx: AppCtx::new(AppState::default()),
        stop: client_stop.clone(),
    };
    let task = tokio::spawn(run_session(reader, writer, MeshDirection::Outbound, ctx));
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if client_registry.select("legacy", None).is_ok()
                && server_registry.select("modern", None).is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("per-peer Off override must complete handshake with Off listener");

    client_stop.cancel();
    accept_stop.cancel();
    session_stop.cancel();
    let _ = task.await;
    handle.shutdown(Duration::from_secs(1)).await;
}

#[test]
fn protocol_round_trip_and_frame_size_limit() {
    let frame = MeshFrame::Call {
        id: 1,
        method: "invoices.create".to_owned(),
        payload: vec![1, 2, 3, 4],
        deadline_ms: 5000,
        meta: vec![("x-caller-app".to_owned(), "orders".to_owned())],
    };
    let encoded = encode_frame(&frame, DEFAULT_MAX_FRAME_BYTES).expect("encode frame");
    let decoded = decode_frame(&encoded, DEFAULT_MAX_FRAME_BYTES).expect("decode frame");
    assert_eq!(frame, decoded);

    let oversized = MeshFrame::StreamItem {
        id: 3,
        data: vec![0u8; 2048],
    };
    assert!(matches!(
        encode_frame(&oversized, 1024),
        Err(MeshError::FrameTooLarge { .. })
    ));
}

#[test]
fn error_codes_and_failure_classes_are_strict() {
    let cases = [
        (
            MeshError::PeerOffline {
                peer: "billing".to_owned(),
            },
            "mesh_peer_unavailable",
            FailureClass::NotExecuted,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            MeshError::PeerDraining {
                peer: "billing".to_owned(),
            },
            "mesh_peer_draining",
            FailureClass::NotExecuted,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            MeshError::Overloaded {
                peer: "billing".to_owned(),
            },
            "mesh_busy",
            FailureClass::NotExecuted,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            MeshError::InstanceIdConflict {
                peer: "billing".to_owned(),
                instance_id: "billing-1".to_owned(),
            },
            "mesh_instance_id_conflict",
            FailureClass::NotExecuted,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            MeshError::DuplicateDirection {
                peer: "billing".to_owned(),
            },
            "mesh_direction_conflict",
            FailureClass::NotExecuted,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            MeshError::Timeout {
                peer: "billing".to_owned(),
                method: "invoices.create".to_owned(),
            },
            "mesh_timeout",
            FailureClass::Indeterminate,
            StatusCode::GATEWAY_TIMEOUT,
        ),
        (
            MeshError::ConnectionLost {
                peer: "billing".to_owned(),
                reason: "reset".to_owned(),
            },
            "mesh_connection_lost",
            FailureClass::Indeterminate,
            StatusCode::BAD_GATEWAY,
        ),
        (
            MeshError::MethodNotFound {
                method: "missing".to_owned(),
            },
            "mesh_method_not_found",
            FailureClass::Settled,
            StatusCode::NOT_FOUND,
        ),
        (
            MeshError::Remote {
                code: "invoice_denied".to_owned(),
                status: 422,
                message: "bad amount".to_owned(),
            },
            "mesh_remote_failed",
            FailureClass::Settled,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ];

    for (err, expected_code, expected_class, expected_status) in cases {
        assert_eq!(err.code(), expected_code);
        assert!(!err.code().ends_with("_error"));
        assert_eq!(err.class(), expected_class);
        let app_err: AppErr = err.into();
        assert_eq!(app_err.status(), expected_status);
        assert_eq!(app_err.code(), Some(expected_code));
    }
}

#[test]
fn remote_timeout_error_maps_to_indeterminate_mesh_timeout() {
    use crate::mesh::error::RemoteError;
    let err = MeshError::from_remote(
        "billing",
        "invoices.slow",
        RemoteError {
            code: "mesh_timeout".to_owned(),
            status: 504,
            message: "remote handler exceeded deadline".to_owned(),
            not_executed: false,
        },
    );
    assert!(matches!(
        err,
        MeshError::Timeout { ref peer, ref method }
            if peer == "billing" && method == "invoices.slow"
    ));
    assert_eq!(err.class(), FailureClass::Indeterminate);
}

#[test]
fn only_unexecuted_busy_replies_indicate_peer_overload() {
    use crate::mesh::error::RemoteError;

    let signal = RemoteError::overloaded();
    assert_eq!(signal.code, "mesh_busy");
    assert_eq!(signal.status, 503);
    assert!(signal.not_executed);
    for peer in ["billing", "orders-2", "目录"] {
        for code in ["mesh_busy", "mesh_overloaded", "mesh_busy_retry"] {
            for status in [409, 429, 503] {
                for not_executed in [false, true] {
                    let remote = RemoteError {
                        code: code.to_owned(),
                        status,
                        message: signal.message.clone(),
                        not_executed,
                    };
                    let mapped = MeshError::from_remote(peer, "orders.place", remote);
                    if code == "mesh_busy" && not_executed {
                        assert_eq!(
                            mapped,
                            MeshError::Overloaded {
                                peer: peer.to_owned()
                            }
                        );
                        assert_eq!(mapped.class(), FailureClass::NotExecuted);
                        let response = AppErr::from(mapped);
                        assert_eq!(response.code(), Some("mesh_busy"));
                        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
                    } else {
                        assert_eq!(mapped.class(), FailureClass::Settled);
                        assert_eq!(
                            mapped,
                            MeshError::Remote {
                                code: code.to_owned(),
                                status,
                                message: signal.message.clone()
                            }
                        );
                    }
                }
            }
        }
    }
}
