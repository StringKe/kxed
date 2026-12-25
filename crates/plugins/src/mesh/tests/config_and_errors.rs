use super::{PSK_PREVIOUS, PSK_PRIMARY};
use crate::mesh::config::{
    DEFAULT_MAX_FRAME_BYTES, MAX_INSTANCE_ID_BYTES, MAX_PEER_CONNECTIONS,
    MAX_PEER_TOTAL_CONNECTIONS, MeshConfig, MeshDialMode, MeshPeerConfig, MeshTlsConfig,
};
use crate::mesh::error::{MeshError, RemoteError};
use crate::mesh::protocol::{MeshFrame, decode_frame, encode_frame};
use kxed_core::{AppErr, CallFailure, ConfigSection, FailureClass, SecretString, StatusCode};
use std::path::PathBuf;
use std::time::Duration;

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
                instance_id: "billing-1".into(),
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
