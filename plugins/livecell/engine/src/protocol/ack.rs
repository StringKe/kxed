//! WebSocket 命令接收确认：浏览器据此区分半开 socket 与执行慢的服务端，期限模型见 docs/LIVECELL.md。

use super::{ClientKind, ClientMessage};

/// 只有握手帧 `payload.ack == true` 的连接才收确认帧：旧浏览器 runtime 会把未知帧当作畸形响应。
pub fn command_ack_requested(connect: &ClientMessage) -> bool {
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
        }
    }

    #[test]
    fn only_a_connect_frame_that_asks_for_acks_receives_them() {
        assert!(command_ack_requested(&connect(json!({ "ack": true }))));
        assert!(!command_ack_requested(&connect(json!({}))));
        assert!(!command_ack_requested(&connect(json!({ "ack": "yes" }))));
        let mut event = connect(json!({ "ack": true }));
        event.kind = ClientKind::Event;
        assert!(!command_ack_requested(&event));
    }

    #[test]
    fn the_ack_frame_names_the_event_without_an_event_id_key() {
        let frame: serde_json::Value = serde_json::from_str(&command_ack_frame("e-1")).unwrap();
        assert_eq!(frame, json!({ "$kxed": "ack", "id": "e-1" }));
    }
}
