use super::*;
use serde_json::json;

fn parse(text: &str) -> Result<Request, BadFrame> {
    Request::parse(&WsFrame::Text(text.to_owned().into()))
}

fn rejected(text: &str) -> Option<String> {
    parse(text).expect_err("the frame is invalid").reference
}

fn event(kind: &str, body: Value, topic: Option<&str>, reference: Option<&str>) -> Request {
    Request::Event(EventFrame {
        kind: kind.to_owned(),
        body,
        topic: topic.map(str::to_owned),
        reference: reference.map(str::to_owned),
    })
}

#[test]
fn event_frames_have_no_type_and_carry_an_optional_ref_and_topic() {
    assert_eq!(
        parse(r#"{"kind":"SendMessage","body":{"text":"hi"},"topic":"room.7","ref":"12"}"#),
        Ok(event(
            "SendMessage",
            json!({"text": "hi"}),
            Some("room.7"),
            Some("12")
        ))
    );
    assert_eq!(
        parse(r#"{"kind":"Typing","body":{}}"#),
        Ok(event("Typing", json!({}), None, None))
    );
    assert_eq!(
        parse(r#"{"kind":"Ping"}"#),
        Ok(event("Ping", Value::Null, None, None)),
        "a missing body is null"
    );
}

#[test]
fn subscribe_carries_ref_payload_and_resume() {
    assert_eq!(
        parse(r#"{"type":"subscribe","topic":"orders.42"}"#),
        Ok(Request::Subscribe(Subscribe {
            topic: "orders.42".to_owned(),
            reference: None,
            payload: None,
            resume: false,
        }))
    );
    assert_eq!(
        parse(
            r#"{"type":"subscribe","topic":"room.7","ref":"3","payload":{"since":41},"resume":true}"#
        ),
        Ok(Request::Subscribe(Subscribe {
            topic: "room.7".to_owned(),
            reference: Some("3".to_owned()),
            payload: Some(json!({"since": 41})),
            resume: true,
        }))
    );
    assert_eq!(
        parse(r#"{"type":"unsubscribe","topic":"news","ref":"9"}"#),
        Ok(Request::Unsubscribe(Unsubscribe {
            topic: "news".to_owned(),
            reference: Some("9".to_owned()),
        }))
    );
}

#[test]
fn bounds_on_kind_topic_and_ref_are_inclusive() {
    let kind = "k".repeat(MAX_KIND_BYTES);
    assert!(parse(&format!(r#"{{"kind":"{kind}"}}"#)).is_ok());
    let kind = "k".repeat(MAX_KIND_BYTES + 1);
    assert_eq!(
        rejected(&format!(r#"{{"kind":"{kind}","ref":"1"}}"#)),
        Some("1".to_owned())
    );
    assert!(parse(r#"{"kind":""}"#).is_err());
    let topic = "t".repeat(MAX_TOPIC_BYTES);
    assert!(parse(&format!(r#"{{"kind":"A","topic":"{topic}"}}"#)).is_ok());
    let topic = "t".repeat(MAX_TOPIC_BYTES + 1);
    assert!(parse(&format!(r#"{{"kind":"A","topic":"{topic}"}}"#)).is_err());
    assert!(parse(&format!(r#"{{"type":"subscribe","topic":"{topic}"}}"#)).is_err());
    let reference = "r".repeat(MAX_REF_BYTES);
    assert!(parse(&format!(r#"{{"kind":"A","ref":"{reference}"}}"#)).is_ok());
    let reference = "r".repeat(MAX_REF_BYTES + 1);
    assert_eq!(
        rejected(&format!(r#"{{"kind":"A","ref":"{reference}"}}"#)),
        None
    );
}

#[test]
fn an_empty_topic_is_rejected_for_every_frame() {
    assert!(parse(r#"{"kind":"A","topic":""}"#).is_err());
    assert!(parse(r#"{"type":"subscribe","topic":""}"#).is_err());
    assert!(parse(r#"{"type":"unsubscribe","topic":""}"#).is_err());
}

#[test]
fn the_type_field_selects_control_frames_and_unknown_types_are_rejected() {
    assert!(parse(r#"{"type":"nudge","topic":"chat.1","event":"typing"}"#).is_err());
    assert!(parse(r#"{"type":"event","kind":"A"}"#).is_err());
    assert!(parse(r#"{"type":7,"kind":"A"}"#).is_err());
    assert!(parse(r#"{"type":"subscribe"}"#).is_err());
}

#[test]
fn malformed_frames_are_rejected_and_keep_a_valid_ref_for_the_reply() {
    for text in [
        "not json",
        "[]",
        "7",
        "null",
        r#"{"body":1}"#,
        r#"{"kind":7}"#,
    ] {
        assert_eq!(rejected(text), None, "{text}");
    }
    assert_eq!(rejected(r#"{"body":1,"ref":"5"}"#), Some("5".to_owned()));
    assert_eq!(
        rejected(r#"{"type":"subscribe","ref":"6"}"#),
        Some("6".to_owned())
    );
    assert_eq!(rejected(r#"{"kind":"A","ref":5}"#), None);
}

#[test]
fn binary_frames_parse_like_text_frames() {
    let frame = WsFrame::Binary(br#"{"kind":"A","ref":"1"}"#.to_vec().into());
    assert_eq!(
        Request::parse(&frame),
        Ok(event("A", Value::Null, None, Some("1")))
    );
}

#[test]
fn parsed_requests_encode_back_to_the_same_value() {
    for text in [
        r#"{"kind":"SendMessage","body":{"n":[1,2.5,null]},"topic":"room.7","ref":"12"}"#,
        r#"{"kind":"Typing"}"#,
        r#"{"type":"subscribe","topic":"room.7","ref":"3","payload":{"since":41},"resume":true}"#,
        r#"{"type":"unsubscribe","topic":"news"}"#,
    ] {
        let request = parse(text).expect("valid frame");
        assert_eq!(
            parse(&String::from_utf8(request.encode()).unwrap()),
            Ok(request)
        );
    }
}

#[test]
fn replies_encode_to_the_documented_bytes() {
    let ok = Reply::ok(
        Some("12".to_owned()),
        Some("room.7".to_owned()),
        Some(json!({"id": 9})),
    );
    assert_eq!(
        ok.text(),
        r#"{"type":"reply","ref":"12","topic":"room.7","ok":true,"body":{"id":9}}"#
    );
    assert_eq!(
        Reply::ok(None, None, None).text(),
        r#"{"type":"reply","ok":true}"#
    );
    let failed = Reply::failed(
        Some("3".to_owned()),
        Some("room.7".to_owned()),
        403,
        "not_subscribed",
    );
    assert_eq!(
        failed.text(),
        r#"{"type":"reply","ref":"3","topic":"room.7","ok":false,"status":403,"error":"not_subscribed"}"#
    );
    assert_eq!(
        Reply::error(Some("Typing".to_owned()), 404, "unknown_event").text(),
        r#"{"type":"error","kind":"Typing","status":404,"error":"unknown_event"}"#
    );
    assert_eq!(
        Reply::error(None, 400, "bad_frame").text(),
        r#"{"type":"error","status":400,"error":"bad_frame"}"#
    );
}

#[test]
fn a_bad_frame_replies_on_the_ref_when_there_is_one() {
    assert_eq!(
        Reply::bad_frame(BadFrame {
            reference: Some("8".to_owned())
        })
        .text(),
        r#"{"type":"reply","ref":"8","ok":false,"status":400,"error":"bad_frame"}"#
    );
    assert_eq!(
        Reply::bad_frame(BadFrame::default()).text(),
        r#"{"type":"error","status":400,"error":"bad_frame"}"#
    );
}
