use super::*;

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
