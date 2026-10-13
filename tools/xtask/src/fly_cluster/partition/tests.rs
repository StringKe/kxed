use super::{cut_off, gauge, owner_side};
use crate::protocol::http::Response;
use std::collections::BTreeMap;

fn response(status: u16, retry_after: bool, body: &str) -> Response {
    let mut headers = BTreeMap::new();
    if retry_after {
        headers.insert("retry-after".to_owned(), "1".to_owned());
    }
    Response {
        status,
        headers,
        set_cookies: Vec::new(),
        body: body.as_bytes().to_vec(),
    }
}

const SAVED: &str = r#"{"event_id":"p-save","effects":[]}"#;
const REMOUNT: &str = r#"{"event_id":"p-save","effects":[{"kind":"remount","reason":"gone"}]}"#;

#[test]
fn a_write_through_a_partitioned_owner_ends_unknown_rejected_or_remounted() {
    assert_eq!(cut_off(&response(409, false, ""), "p-save").unwrap(), "409");
    assert_eq!(
        cut_off(&response(503, true, ""), "p-save").unwrap(),
        "503+retry-after"
    );
    assert_eq!(
        cut_off(&response(200, false, REMOUNT), "p-save").unwrap(),
        "remount reason=gone"
    );
}

#[test]
fn a_reported_success_or_an_unbounded_rejection_through_a_cut_owner_fails() {
    for (status, retry_after, body) in [
        (200, false, SAVED),
        (409, true, ""),
        (
            409,
            false,
            r#"{"error":"livecell revision mismatch: expected 1, received 0"}"#,
        ),
        (503, false, ""),
        (500, false, ""),
    ] {
        let outcome = cut_off(&response(status, retry_after, body), "p-save");
        assert!(outcome.is_err(), "{status} retry_after={retry_after}");
    }
}

#[test]
fn the_owner_side_of_the_fork_may_save_or_refuse_with_a_retryable_answer() {
    assert_eq!(
        owner_side(&response(200, false, SAVED)).unwrap(),
        "accepted on the forked page"
    );
    assert!(owner_side(&response(503, true, "")).is_ok());
    assert!(owner_side(&response(200, false, REMOUNT)).is_ok());
    let failed = r#"{"event_id":"p-save","effects":[],"error":{"code":"component_conflict"}}"#;
    assert!(owner_side(&response(200, false, failed)).is_err());
    assert!(owner_side(&response(409, false, "")).is_err());
}

#[test]
fn gauges_are_read_from_their_exact_family_line() {
    let text = "# TYPE kxed_livecell_pages gauge\nkxed_livecell_pages_total 9\nkxed_livecell_pages 0\nkxed_fabric_live_nodes 3\n";
    assert_eq!(gauge(text, "kxed_livecell_pages"), Some(0.0));
    assert_eq!(gauge(text, "kxed_fabric_live_nodes"), Some(3.0));
    assert_eq!(gauge(text, "kxed_livecell_sessions"), None);
}
