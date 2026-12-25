use super::*;

#[test]
fn rejects_unknown_fields() {
    let input = br#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"event","target":"save","payload":{},"extra":true}"#;
    assert!(matches!(
        ClientMessage::decode(input),
        Err(ProtocolError::InvalidJson(_))
    ));
}

#[test]
fn guard_is_optional_bounded_and_omitted_when_absent() {
    let message = |guard: &str| {
        r#"{"version":1,"connection":"c","page":"p",GUARD"csrf":"x","revision":0,"event_id":"e","kind":"connect","target":"connect"}"#.replace("GUARD", guard)
    };
    let absent = ClientMessage::decode(message("").as_bytes()).unwrap();
    assert_eq!(absent.guard, None);
    assert!(!serde_json::to_string(&absent).unwrap().contains("guard"));
    let admin = ClientMessage::decode(message(r#""guard":"admin","#).as_bytes()).unwrap();
    assert_eq!(admin.guard.as_deref(), Some("admin"));
    assert!(
        serde_json::to_string(&admin)
            .unwrap()
            .contains(r#""guard":"admin""#)
    );
    let longest = "g".repeat(limits::MAX_GUARD_BYTES);
    assert!(ClientMessage::decode(message(&format!(r#""guard":"{longest}","#)).as_bytes()).is_ok());

    assert!(matches!(
        ClientMessage::decode(message(r#""guard":"","#).as_bytes()),
        Err(ProtocolError::EmptyField("guard"))
    ));
    assert!(matches!(
        ClientMessage::decode(message(&format!(r#""guard":"{longest}g","#)).as_bytes()),
        Err(ProtocolError::FieldTooLong("guard"))
    ));
}

#[test]
fn rejects_unknown_protocol_version() {
    let input = br#"{"version":2,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"event","target":"save"}"#;
    assert!(matches!(
        ClientMessage::decode(input),
        Err(ProtocolError::UnsupportedVersion(2))
    ));
}

#[test]
fn rejects_messages_over_the_protocol_limit() {
    let input = serde_json::json!({
        "version": 1,
        "connection": "c",
        "page": "p",
        "csrf": "x",
        "revision": 0,
        "event_id": "e",
        "kind": "event",
        "target": "save",
        "payload": {"value": "x".repeat(MAX_CLIENT_MESSAGE_BYTES)}
    });
    assert!(matches!(
        ClientMessage::decode(input.to_string().as_bytes()),
        Err(ProtocolError::MessageTooLarge {
            limit: MAX_CLIENT_MESSAGE_BYTES
        })
    ));
}

#[test]
fn configurable_limits_apply_to_the_whole_message_and_operation_batch() {
    let input = br#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"event","target":"root","updates":[{"path":"name","value":"value"}],"calls":[{"method":"save"}]}"#;
    assert!(matches!(
        ClientMessage::decode_with_limits(input, input.len() - 1, 2),
        Err(ProtocolError::MessageTooLarge { .. })
    ));
    assert!(matches!(
        ClientMessage::decode_with_limits(input, input.len(), 1),
        Err(ProtocolError::TooManyOperations { limit: 1 })
    ));
}

#[test]
fn payload_floats_with_large_exponents_survive_a_reencode() {
    let input = br#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"event","target":"root","calls":[{"method":"refresh","params":[35555555655555555555555555555555555555555555555555555]}]}"#;
    let message = ClientMessage::decode(input).unwrap();
    let again = ClientMessage::decode(&serde_json::to_vec(&message).unwrap()).unwrap();
    assert_eq!(again, message);
}

#[test]
fn decodes_structured_updates_and_calls() {
    let input = br#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"event","target":"root","updates":[{"path":"field:query","value":"rust"}],"calls":[{"method":"save","params":[1],"metadata":{"source":"button"}}]}"#;
    let message = ClientMessage::decode(input).unwrap();
    assert_eq!(message.updates[0].path, "field:query");
    assert_eq!(message.calls[0].method, "save");
    assert_eq!(message.calls[0].params, [serde_json::json!(1)]);
}

#[test]
fn events_and_queries_require_structured_operations() {
    let event = br#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"event","target":"save"}"#;
    assert!(matches!(
        ClientMessage::decode(event),
        Err(ProtocolError::MissingOperations)
    ));
    let query = br#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"q","kind":"query","target":"find"}"#;
    assert!(matches!(
        ClientMessage::decode(query),
        Err(ProtocolError::MissingOperations)
    ));
}

#[test]
fn lifecycle_commands_reject_mutation_operations() {
    let connect = br#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"connect","target":"connect","calls":[{"method":"save"}]}"#;
    assert!(matches!(
        ClientMessage::decode(connect),
        Err(ProtocolError::InvalidOperations)
    ));
}

#[test]
fn custom_effect_serializes_with_its_registered_kind() {
    let effect = Effect::custom("plugin:toast", serde_json::json!({"message": "saved"})).unwrap();
    assert_eq!(
        serde_json::to_value(effect).unwrap(),
        serde_json::json!({"kind": "plugin:toast", "payload": {"message": "saved"}})
    );
    assert!(matches!(
        Effect::custom("morph", Value::Null),
        Err(ProtocolError::ReservedEffectKind)
    ));
    assert!(matches!(
        Effect::custom("remount", Value::Null),
        Err(ProtocolError::ReservedEffectKind)
    ));
}

#[test]
fn stream_and_append_html_effects_serialize_with_their_kind_tags_and_reserve_them() {
    let insert = |at| Effect::StreamInsert {
        name: "messages".to_string(),
        key: "m7".to_string(),
        html: "<li>hi</li>".to_string(),
        at,
    };
    assert_eq!(
        serde_json::to_value(insert(StreamAt::end())).unwrap(),
        serde_json::json!({"kind": "stream_insert", "name": "messages", "key": "m7", "html": "<li>hi</li>", "at": "end"})
    );
    assert_eq!(
        serde_json::to_value(insert(StreamAt::start().limit(50))).unwrap(),
        serde_json::json!({"kind": "stream_insert", "name": "messages", "key": "m7", "html": "<li>hi</li>", "at": "start", "limit": 50})
    );
    assert_eq!(StreamAt::end().limit(0).max_items(), Some(1));
    assert_eq!(
        serde_json::to_value(Effect::StreamDelete {
            name: "messages".to_string(),
            key: "m7".to_string(),
        })
        .unwrap(),
        serde_json::json!({"kind": "stream_delete", "name": "messages", "key": "m7"})
    );
    assert_eq!(
        serde_json::to_value(Effect::Append {
            target: "log".to_string(),
            html: "<li>token</li>".to_string(),
        })
        .unwrap(),
        serde_json::json!({"kind": "append", "target": "log", "html": "<li>token</li>"})
    );
    for kind in ["append", "stream_insert", "stream_delete"] {
        assert!(matches!(
            Effect::custom(kind, Value::Null),
            Err(ProtocolError::ReservedEffectKind)
        ));
    }
}

#[test]
fn remount_effect_serializes_as_a_two_field_control_signal() {
    assert_eq!(
        serde_json::to_value(Effect::Remount {
            reason: crate::RemountReason::Gone
        })
        .unwrap(),
        serde_json::json!({"kind": "remount", "reason": "gone"})
    );
    assert_eq!(
        serde_json::to_value(Effect::Remount {
            reason: crate::RemountReason::Unavailable
        })
        .unwrap(),
        serde_json::json!({"kind": "remount", "reason": "unavailable"})
    );
}

#[test]
fn remount_accepts_field_updates_and_a_long_navigation_target() {
    let updates = r#"[{"path":"field:name","value":"alice"},{"path":"field:members.0.email","value":"a@b.c"}]"#;
    let long_target = format!("/list?{}", "f=x&".repeat(200));
    assert!(long_target.len() > 256 && long_target.len() <= MAX_REMOUNT_TARGET_BYTES);
    let input = r#"{"version":1,"connection":"c","page":"dead","csrf":"x","revision":0,"event_id":"e","kind":"remount","target":"TARGET","updates":UPDATES}"#
        .replace("TARGET", &long_target)
        .replace("UPDATES", updates);
    let message = ClientMessage::decode(input.as_bytes()).unwrap();
    assert_eq!(message.kind, ClientKind::Remount);
    assert_eq!(message.updates.len(), 2);
}

#[test]
fn remount_rejects_calls_and_updates_outside_the_field_namespace() {
    let with_calls = br#"{"version":1,"connection":"c","page":"dead","csrf":"x","revision":0,"event_id":"e","kind":"remount","target":"/form","calls":[{"method":"save"}]}"#;
    assert!(matches!(
        ClientMessage::decode(with_calls),
        Err(ProtocolError::InvalidOperations)
    ));
    let with_plain_update = br#"{"version":1,"connection":"c","page":"dead","csrf":"x","revision":0,"event_id":"e","kind":"remount","target":"/form","updates":[{"path":"component.value","value":1}]}"#;
    assert!(matches!(
        ClientMessage::decode(with_plain_update),
        Err(ProtocolError::InvalidOperations)
    ));
}

#[test]
fn url_target_budget_excludes_component_scoped_kinds() {
    let long_target = format!("/list?{}", "f=x&".repeat(200));
    assert!(long_target.len() > 256);
    let remount = r#"{"version":1,"connection":"c","page":"dead","csrf":"x","revision":0,"event_id":"e","kind":"remount","target":"TARGET"}"#
        .replace("TARGET", &long_target);
    assert!(ClientMessage::decode(remount.as_bytes()).is_ok());
    let event = r#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"event","target":"TARGET","calls":[{"method":"save"}]}"#
        .replace("TARGET", &long_target);
    assert!(matches!(
        ClientMessage::decode(event.as_bytes()),
        Err(ProtocolError::FieldTooLong(_))
    ));
    let oversized_target = format!("/{}", "f".repeat(MAX_REMOUNT_TARGET_BYTES));
    let oversized = r#"{"version":1,"connection":"c","page":"dead","csrf":"x","revision":0,"event_id":"e","kind":"remount","target":"TARGET"}"#
        .replace("TARGET", &oversized_target);
    assert!(matches!(
        ClientMessage::decode(oversized.as_bytes()),
        Err(ProtocolError::FieldTooLong(_))
    ));
}

#[test]
fn navigate_accepts_url_length_targets_and_rejects_oversized_ones() {
    let long_target = format!("/orders?{}", "status=open&".repeat(120));
    assert!(long_target.len() > 256 && long_target.len() <= MAX_REMOUNT_TARGET_BYTES);
    let navigate = r#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"navigate","target":"TARGET"}"#
        .replace("TARGET", &long_target);
    let message = ClientMessage::decode(navigate.as_bytes()).unwrap();
    assert_eq!(message.kind, ClientKind::Navigate);
    assert_eq!(message.target, long_target);

    let oversized_target = format!("/{}", "f".repeat(MAX_REMOUNT_TARGET_BYTES));
    let oversized = r#"{"version":1,"connection":"c","page":"p","csrf":"x","revision":0,"event_id":"e","kind":"navigate","target":"TARGET"}"#
        .replace("TARGET", &oversized_target);
    assert!(matches!(
        ClientMessage::decode(oversized.as_bytes()),
        Err(ProtocolError::FieldTooLong("target"))
    ));
}
