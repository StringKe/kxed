use super::{alongside, handshake_trace};

#[test]
fn handshake_trace_extracts_valid_w3c_traceparent_header() {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        "traceparent",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
            .parse()
            .unwrap(),
    );
    let parsed = handshake_trace(&headers).expect("valid traceparent");
    assert_eq!(parsed.trace_id[0], 0x4b);
    assert_eq!(parsed.parent_id[7], 0xb7);
    assert_eq!(parsed.flags, 1);
}

#[tokio::test]
async fn a_read_pump_flooded_with_control_frames_does_not_starve_the_handler() {
    let flooded = async {
        loop {
            tokio::task::consume_budget().await;
        }
    };
    let handler = async {
        for _ in 0..1_000 {
            tokio::task::consume_budget().await;
        }
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, alongside(handler, flooded))
        .await
        .expect("the handler finishes while the pump always has work");
}
