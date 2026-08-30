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
}
