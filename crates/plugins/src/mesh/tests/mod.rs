mod frame_limit;
mod invariants;
mod peer_acl;
mod property;
#[cfg(feature = "security")]
mod security_interop;
mod wan;

use crate::mesh::auth::{build_hello, verify_hello};
use crate::mesh::config::{MeshConfig, MeshPeerConfig, DEFAULT_MAX_FRAME_BYTES};
use crate::mesh::error::MeshError;
use crate::mesh::protocol::{decode_frame, encode_frame, MeshFrame, MESH_PROTOCOL_VERSION};
use kxed_core::{AppErr, CallFailure, ConfigSection, FailureClass, SecretString, StatusCode};

const PSK_PRIMARY: &str = "0123456789abcdef0123456789abcdef";
const PSK_PREVIOUS: &str = "fedcba9876543210fedcba9876543210";
const PSK_WRONG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn config_validation_enforces_psk_and_limits() {
    let mut cfg = MeshConfig::default();
    assert!(cfg.validate().is_ok(), "disabled default config is valid");

    cfg.enabled = true;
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

    cfg.enabled = false;
    cfg.psk = None;
    assert!(cfg.validate().is_ok(), "disabled mesh skips psk check");
}

#[test]
fn hello_auth_supports_rotation_and_rejects_wrong_psk_or_allowlist() {
    let primary = SecretString::from(PSK_PRIMARY.to_owned());
    let previous = SecretString::from(PSK_PREVIOUS.to_owned());
    let wrong = SecretString::from(PSK_WRONG.to_owned());

    let hello_primary = build_hello("orders", "inst-1", &primary);
    assert!(verify_hello(&hello_primary, &[&primary], &[]).is_ok());
    assert!(verify_hello(&hello_primary, &[&primary], &["orders".to_owned()]).is_ok());

    let hello_prev = build_hello("orders", "inst-2", &previous);
    assert!(verify_hello(&hello_prev, &[&primary, &previous], &[]).is_ok());
    assert!(matches!(
        verify_hello(&hello_prev, &[&primary], &[]),
        Err(MeshError::AuthFailed { .. })
    ));

    let hello_wrong = build_hello("orders", "inst-3", &wrong);
    assert!(matches!(
        verify_hello(&hello_wrong, &[&primary, &previous], &[]),
        Err(MeshError::AuthFailed { .. })
    ));

    assert!(matches!(
        verify_hello(&hello_primary, &[&primary], &["billing".to_owned()]),
        Err(MeshError::PeerNotAllowed { peer }) if peer == "orders"
    ));

    let mut bad_version = hello_primary.clone();
    bad_version.protocol_version = MESH_PROTOCOL_VERSION + 1;
    assert!(matches!(
        verify_hello(&bad_version, &[&primary], &[]),
        Err(MeshError::AuthFailed { .. })
    ));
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
