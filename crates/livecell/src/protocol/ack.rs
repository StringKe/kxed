//! WebSocket 命令接收确认：浏览器据此区分半开 socket 与执行慢的服务端，期限模型见 plugins/livecell/engine/docs/LIVECELL.md。

use super::{ClientKind, ClientMessage};

/// 只有握手帧 `payload.ack == true` 的连接才收确认帧：未声明该能力的浏览器 runtime 会把未知帧当作畸形响应。
pub fn is_command_ack_requested(connect: &ClientMessage) -> bool {
    connect.kind == ClientKind::Connect
        && connect
            .payload
            .get("ack")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
}

/// 确认帧与分片帧同属 `$kxed` 控制帧，键名用 `id` 而不是 `event_id`：浏览器按 `event_id` 结算命令。
pub fn command_ack_frame(event_id: &str) -> String {
    serde_json::json!({ "$kxed": "ack", "id": event_id }).to_string()
}

#[derive(serde::Deserialize)]
struct ProbeFrame {
    #[serde(rename = "$kxed")]
    marker: String,
    id: String,
}

/// 浏览器探活帧 `{"$kxed":"ping","id":...}` 的 id：服务端只回同 id 的确认帧，不解码为命令、不执行。
pub fn probe_frame_id(frame: &[u8]) -> Option<String> {
    serde_json::from_slice::<ProbeFrame>(frame)
        .ok()
        .filter(|probe| probe.marker == "ping" && !probe.id.is_empty())
        .map(|probe| probe.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn connect(payload: serde_json::Value) -> ClientMessage {
        ClientMessage {
            version: crate::PROTOCOL_VERSION,
            connection: "connection".to_string(),
            page: "page".to_string(),
            guard: None,
            csrf: "csrf".to_string(),
            revision: 0,
            event_id: "connect".to_string(),
            kind: ClientKind::Connect,
            target: "connect".to_string(),
            payload,
            updates: Vec::new(),
            calls: Vec::new(),
            last_applied_seq: None,
        }
    }

    #[test]
    fn only_a_connect_frame_that_asks_for_acks_receives_them() {
        assert!(is_command_ack_requested(&connect(json!({ "ack": true }))));
        assert!(!is_command_ack_requested(&connect(json!({}))));
        assert!(!is_command_ack_requested(&connect(json!({ "ack": "yes" }))));
        let mut event = connect(json!({ "ack": true }));
        event.kind = ClientKind::Event;
        assert!(!is_command_ack_requested(&event));
    }

    #[test]
    fn the_ack_frame_names_the_event_without_an_event_id_key() {
        let frame: serde_json::Value = serde_json::from_str(&command_ack_frame("e-1")).unwrap();
        assert_eq!(frame, json!({ "$kxed": "ack", "id": "e-1" }));
    }

    #[test]
    fn only_a_ping_control_frame_with_an_id_is_a_probe() {
        let frame = |value: serde_json::Value| value.to_string().into_bytes();
        assert_eq!(
            probe_frame_id(&frame(json!({ "$kxed": "ping", "id": "p-1" }))).as_deref(),
            Some("p-1")
        );
        assert_eq!(
            probe_frame_id(&frame(json!({ "$kxed": "ping", "id": "" }))),
            None
        );
        assert_eq!(
            probe_frame_id(&frame(json!({ "$kxed": "ping", "id": 1 }))),
            None
        );
        assert_eq!(
            probe_frame_id(&frame(json!({ "$kxed": "ack", "id": "p-1" }))),
            None
        );
        let command = serde_json::to_vec(&connect(json!({ "id": "p-1" }))).unwrap();
        assert_eq!(probe_frame_id(&command), None);
    }
}
