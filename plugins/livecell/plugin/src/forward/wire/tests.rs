use super::{ForwardWireError, LcHeader, LcOp, LC_VIEWER_FIELD_BYTES};
use kxed_livecell::Viewer;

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
