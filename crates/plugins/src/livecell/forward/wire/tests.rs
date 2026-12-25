use super::{
    ForwardWireError, LC_VERSION, LC_VIEWER_FIELD_BYTES, LcHeader, LcOp, LcRelay, LcRelayBody,
    LcRelayDelivery, LcRelayTarget,
};
use kxed_livecell::Viewer;

const BUMP: &str = "forward wire layout changed: bump LC_VERSION with this golden";

/// 字节 golden：锁定线上帧字节布局，防止字段改名、换序或 enum 表示变更破坏跨进程解码，补足 round-trip 测试盲区。
#[test]
fn header_bytes_match_the_golden_for_this_wire_version() {
    let viewer = Viewer::authenticated("alice")
        .with_tenant("alpha")
        .with_auth_session("s")
        .with_guard("admin");
    let header = LcHeader {
        channel: 7,
        ..LcHeader::from_viewer([1, 2, 3, 4, 5, 6, 7, 8], LcOp::Connect, &viewer)
    };
    let golden = br#"{"version":6,"epoch":[1,2,3,4,5,6,7,8],"op":"Connect","channel":7,"guard":"admin","subject":"alice","tenant":"alpha","auth_session":"s"}"#;
    assert_eq!(
        header.encode().unwrap().as_ref(),
        golden.as_slice(),
        "{BUMP}"
    );
    let op = LcOp::Fetch {
        stream: 3,
        index: 1,
    };
    let fetch = LcHeader::from_viewer([0; 8], op, &Viewer::anonymous());
    let golden = br#"{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":{"Fetch":{"stream":3,"index":1}},"channel":0,"guard":null,"subject":null,"tenant":null,"auth_session":null}"#;
    assert_eq!(
        fetch.encode().unwrap().as_ref(),
        golden.as_slice(),
        "{BUMP}"
    );
    assert_eq!(LcHeader::decode(golden).unwrap().op, op);
}

#[test]
fn relay_body_bytes_match_the_golden_for_this_wire_version() {
    let cases = [
        (
            LcRelayBody::Inline(LcRelay {
                target: LcRelayTarget::Topic("orders".to_owned()),
                delivery: LcRelayDelivery {
                    effect: serde_json::json!({"kind": "morph"}),
                    assets: Vec::new(),
                },
                seq: 9,
            }),
            r#"{"inline":{"target":{"topic":"orders"},"delivery":{"effect":{"kind":"morph"},"assets":[]},"seq":9}}"#,
        ),
        (
            LcRelayBody::Inline(LcRelay {
                target: LcRelayTarget::All,
                delivery: LcRelayDelivery {
                    effect: serde_json::json!({"kind": "morph"}),
                    assets: Vec::new(),
                },
                seq: 0,
            }),
            r#"{"inline":{"target":"all","delivery":{"effect":{"kind":"morph"},"assets":[]},"seq":0}}"#,
        ),
        (
            LcRelayBody::Stream {
                stream: 3,
                chunks: 2,
            },
            r#"{"stream":{"stream":3,"chunks":2}}"#,
        ),
        (
            LcRelayBody::Retire {
                page: "p".to_owned(),
                session: "s".to_owned(),
            },
            r#"{"retire":{"page":"p","session":"s"}}"#,
        ),
    ];
    for (body, golden) in cases {
        assert_eq!(serde_json::to_string(&body).unwrap(), golden, "{BUMP}");
        let decoded: LcRelayBody = serde_json::from_str(golden).unwrap();
        assert_eq!(serde_json::to_string(&decoded).unwrap(), golden, "{BUMP}");
    }
}

#[test]
fn relay_effects_keep_large_exponent_floats_across_nodes() {
    let body = br#"{"inline":{"target":{"topic":"orders"},"delivery":{"effect":{"kind":"morph","total":4111111111055555555555},"assets":[]},"seq":0}}"#;
    let first = serde_json::to_vec(&serde_json::from_slice::<LcRelayBody>(body).unwrap()).unwrap();
    let again =
        serde_json::to_vec(&serde_json::from_slice::<LcRelayBody>(&first).unwrap()).unwrap();
    assert_eq!(again, first);
}

#[test]
fn stream_and_append_html_effects_round_trip_through_the_relay_codec() {
    use kxed_livecell::{Effect, StreamAt};
    let effects = [
        Effect::Append {
            target: "log".to_string(),
            html: "<li>token</li>".to_string(),
        },
        Effect::StreamInsert {
            name: "messages".to_string(),
            key: "m1".to_string(),
            html: "<li>hi</li>".to_string(),
            at: StreamAt::start().limit(30),
        },
        Effect::StreamInsert {
            name: "messages".to_string(),
            key: "m2".to_string(),
            html: String::new(),
            at: StreamAt::end(),
        },
        Effect::StreamDelete {
            name: "messages".to_string(),
            key: "m1".to_string(),
        },
    ];
    for effect in effects {
        let value = super::effect_to_value(&effect).unwrap();
        assert_eq!(super::effect_from_value(value).unwrap(), effect);
    }
    for broken in [
        serde_json::json!({"kind": "stream_insert", "name": "m", "key": "k", "html": "", "at": "middle"}),
        serde_json::json!({"kind": "stream_insert", "name": "m", "key": "k", "html": "", "at": "end", "limit": 0}),
        serde_json::json!({"kind": "stream_insert", "name": "m", "key": 7, "html": "", "at": "end"}),
        serde_json::json!({"kind": "stream_delete", "name": "m"}),
        serde_json::json!({"kind": "append", "target": "log"}),
    ] {
        assert!(super::effect_from_value(broken).is_err());
    }
}

#[test]
fn mesh_round_trip_preserves_authenticated_session_without_debug_disclosure() {
    let viewer = Viewer::authenticated("alice")
        .with_tenant("alpha")
        .with_auth_session("secret-session");
    let header = LcHeader::from_viewer([1; 8], LcOp::Connect, &viewer);
    let restored = LcHeader::decode(&header.encode().unwrap()).unwrap();
    assert_eq!(restored.viewer(), viewer);
    assert!(!format!("{restored:?}").contains("secret-session"));
}

#[test]
fn mesh_round_trip_keeps_only_the_sso_binding() {
    let viewer = Viewer::authenticated("alice").with_sso_session_id(Some("one-device"));
    let header = LcHeader::from_viewer([1; 8], LcOp::Connect, &viewer);
    let encoded = header.encode().unwrap();
    assert!(!String::from_utf8_lossy(&encoded).contains("one-device"));
    let restored = LcHeader::decode(&encoded).unwrap();
    assert!(restored.viewer().auth_session().is_none());
    assert_eq!(restored.viewer(), viewer);
    assert_ne!(restored.viewer(), Viewer::authenticated("alice"));
    assert!(!format!("{restored:?}").contains("sso_session_binding"));
}

#[test]
fn mesh_round_trip_carries_the_guard_for_signed_in_and_anonymous_viewers() {
    for viewer in [
        Viewer::authenticated("root")
            .with_guard("admin")
            .with_auth_session("admin-session"),
        Viewer::authenticated("alice")
            .with_guard("admin")
            .with_auth_session("acting-session")
            .with_impersonator("root"),
        Viewer::anonymous().with_guard("admin"),
        Viewer::anonymous(),
    ] {
        let header = LcHeader::from_viewer([2; 8], LcOp::Message, &viewer);
        let restored = LcHeader::decode(&header.encode().unwrap()).unwrap();
        assert_eq!(restored.viewer(), viewer);
    }
}

#[test]
fn headers_from_the_previous_wire_version_are_rejected() {
    let previous = br#"{"version":2,"epoch":[0,0,0,0,0,0,0,0],"op":"Render","channel":0,"subject":"root","tenant":null,"auth_session":null}"#;
    assert!(matches!(
        LcHeader::decode(previous),
        Err(ForwardWireError::VersionMismatch)
    ));
    let renamed_op = format!(
        r#"{{"version":{LC_VERSION},"epoch":[0,0,0,0,0,0,0,0],"op":"Paint","channel":0,"guard":null,"subject":null,"tenant":null,"auth_session":null}}"#
    );
    assert!(matches!(
        LcHeader::decode(renamed_op.as_bytes()),
        Err(ForwardWireError::Malformed)
    ));
    assert!(matches!(
        LcHeader::decode(b"not json"),
        Err(ForwardWireError::Malformed)
    ));
    let oversized = Viewer::authenticated("root").with_guard("g".repeat(LC_VIEWER_FIELD_BYTES + 1));
    let header = LcHeader::from_viewer([1; 8], LcOp::Connect, &oversized);
    assert_eq!(header.encode(), Err(ForwardWireError::HeaderTooLarge));
}

#[test]
fn both_encoding_and_decoding_enforce_identity_field_limits() {
    let viewer =
        Viewer::authenticated("alice").with_auth_session("x".repeat(LC_VIEWER_FIELD_BYTES + 1));
    let header = LcHeader::from_viewer([1; 8], LcOp::Connect, &viewer);
    assert_eq!(header.encode(), Err(ForwardWireError::HeaderTooLarge));
    assert!(matches!(
        LcHeader::decode(&serde_json::to_vec(&header).unwrap()),
        Err(ForwardWireError::HeaderTooLarge)
    ));
}

#[test]
fn header_round_trip_preserves_custom_principal_type() {
    let expected = kxed_core::auth::PrincipalUid::new("Employee", "aping").unwrap();
    let viewer = Viewer::authenticated("aping")
        .with_guard("user")
        .with_principal(expected.clone());
    let encoded = LcHeader::from_viewer([7; 8], LcOp::Connect, &viewer)
        .encode()
        .unwrap();
    let decoded = LcHeader::decode(&encoded).unwrap();
    assert_eq!(decoded.viewer().principal(), Some(expected));
}
