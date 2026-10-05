use super::{ForwardWireError, LcHeader, LcOp, LcRelayBody, LC_VIEWER_FIELD_BYTES};
use kxed_livecell::Viewer;

#[test]
fn relay_effects_keep_large_exponent_floats_across_nodes() {
    let body = br#"{"inline":{"target":{"topic":"orders"},"delivery":{"effect":{"kind":"morph","total":4111111111055555555555},"assets":[]},"seq":0}}"#;
    let first = serde_json::to_vec(&serde_json::from_slice::<LcRelayBody>(body).unwrap()).unwrap();
    let again =
        serde_json::to_vec(&serde_json::from_slice::<LcRelayBody>(&first).unwrap()).unwrap();
    assert_eq!(again, first);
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
fn mesh_round_trip_carries_the_guard_for_signed_in_and_anonymous_viewers() {
    for viewer in [
        Viewer::authenticated("root")
            .with_guard("admin")
            .with_auth_session("admin-session"),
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
        Err(ForwardWireError::HeaderTooLarge)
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
