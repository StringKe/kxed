use super::*;
use kxed_livecell::{LiveError, LiveErrorKind};

const SECRET: &str = "postgres://user:hunter2@db.internal:5432";

fn round_trip(error: LiveError) -> (u16, Bytes, RuntimeError) {
    let (reply, body) = match owner_failure(RuntimeError::Component(error)) {
        Ok(pair) => pair,
        Err(_) => panic!("a component failure must answer with a typed reply"),
    };
    let LcReply::Inline { http_status, .. } = reply else {
        panic!("component failures reply inline: {reply:?}");
    };
    let restored = failure_from_reply(&body, "livecell notify reply");
    (http_status, body, restored)
}

#[test]
fn a_public_component_failure_keeps_kind_message_and_field_across_nodes() {
    let (status, body, restored) = round_trip(
        LiveError::invalid("标题不能为空")
            .on_field("title")
            .with_source(SECRET),
    );
    assert_eq!(status, 422);
    assert!(!String::from_utf8_lossy(&body).contains("hunter2"));
    assert_eq!(
        restored,
        RuntimeError::Component(LiveError::invalid("标题不能为空").on_field("title"))
    );
    let (status, _, restored) = round_trip(LiveError::forbidden("无权查看"));
    assert_eq!(status, 403);
    assert_eq!(
        restored,
        RuntimeError::Component(LiveError::forbidden("无权查看"))
    );
}

#[test]
fn a_private_component_failure_crosses_nodes_without_its_detail() {
    for (error, kind, status) in [
        (LiveError::internal(SECRET), LiveErrorKind::Internal, 500),
        (
            LiveError::unavailable(SECRET),
            LiveErrorKind::Unavailable,
            503,
        ),
    ] {
        let (http_status, body, restored) = round_trip(error);
        assert_eq!(http_status, status);
        assert!(!String::from_utf8_lossy(&body).contains("hunter2"));
        let RuntimeError::Component(restored) = restored else {
            panic!("a component failure restores as a component failure");
        };
        assert_eq!(restored.kind(), kind);
        assert!(!restored.detail().contains("hunter2"));
    }
}

fn event(bytes: usize) -> Effect {
    Effect::Event {
        name: "livecell:notification".to_string(),
        payload: serde_json::Value::String("n".repeat(bytes)),
    }
}

#[test]
fn a_committed_action_whose_reply_outgrows_one_frame_is_reported_as_outcome_unknown() {
    let (reply, body) = match effect_reply(&event(LC_INLINE_BYTES)) {
        Ok(pair) => pair,
        Err(_) => panic!("an oversized reply must still answer with a typed failure"),
    };
    assert!(
        matches!(
            reply,
            LcReply::Inline {
                http_status: 409,
                ..
            }
        ),
        "{reply:?}"
    );
    assert!(body.len() <= LC_INLINE_BYTES);
    let error = failure_from_reply(&body, "livecell notification action reply");
    assert_eq!(error, RuntimeError::OutcomeUnknown);
}

#[test]
fn a_reply_within_one_frame_still_carries_the_effect() {
    let (reply, body) = match effect_reply(&event(16)) {
        Ok(pair) => pair,
        Err(_) => panic!("a small effect must serialize"),
    };
    assert!(
        matches!(
            reply,
            LcReply::Inline {
                http_status: 200,
                ..
            }
        ),
        "{reply:?}"
    );
    assert!(effect_from_reply(&body).is_ok());
}
