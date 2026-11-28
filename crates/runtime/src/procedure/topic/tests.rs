use super::*;
use crate::procedure::Delivery;
use kxed_core::StatusCode;
use std::borrow::Cow;

fn sample() -> Cow<'static, str> {
    Cow::Borrowed("test::TopicSample")
}

static DECL: EventRegistration = EventRegistration {
    name: sample,
    topic: "order.{id}",
    delivery: Delivery::Ordered,
};

#[test]
fn a_template_fills_its_placeholder_from_input_or_from_the_publish_key() {
    let input = serde_json::json!({ "id": 42, "note": "x" });
    assert_eq!(topic_of(&DECL, &input).unwrap(), "order.42");
    assert_eq!(topic_for(&DECL, "42").unwrap(), "order.42");
    // 发布方给的是占位本身的值，字段名只在订阅侧有意义。
    assert_eq!(topic_for(&DECL, "abc").unwrap(), "order.abc");
}

#[test]
fn missing_or_unusable_keys_are_rejected_before_any_delivery() {
    let missing = topic_of(&DECL, &serde_json::json!({ "note": "x" })).unwrap_err();
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    let object = topic_of(&DECL, &serde_json::json!({ "id": { "nested": 1 } })).unwrap_err();
    assert_eq!(object.status(), StatusCode::BAD_REQUEST);
    for key in ["", "  ", "a/b"] {
        assert_eq!(
            topic_for(&DECL, key).unwrap_err().status(),
            StatusCode::BAD_REQUEST,
            "{key:?}"
        );
    }
}

#[test]
fn templates_must_hold_exactly_one_placeholder() {
    assert_eq!(split("order.{id}"), Some(("order.", "id", "")));
    assert_eq!(split("{id}.events"), Some(("", "id", ".events")));
    for template in ["order", "order.{id}.{other}", "order.{}", "order.{id"].iter() {
        assert_eq!(split(template), None, "{template}");
    }
}
