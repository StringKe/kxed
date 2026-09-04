//! 接入节点合成的控制信号体：不经 owner engine 编码，直接拼 ServerMessage 的 JSON。

use bytes::Bytes;
use kxed_livewire::{LocalAddressing, PageAddressing, PROTOCOL_VERSION};

/// Missing 与 Gone 才产出 200 + Remount，其余失败保持 503 + Retry-After，
/// 绝不把转发失败洗成重挂。event_id 必须回显触发命令：浏览器靠它让在途命令失败，
/// 缺了它 remount 命令会被 CommandPump 的 active 守卫永久卡在队列里。
pub(crate) fn gone_response_body(page: &str, revision: u64, event_id: Option<&str>) -> Bytes {
    remount_body(page, revision, "gone", event_id)
}

pub(crate) fn unavailable_response_body(
    page: &str,
    revision: u64,
    event_id: Option<&str>,
) -> Bytes {
    remount_body(page, revision, "unavailable", event_id)
}

fn remount_body(page: &str, revision: u64, reason: &'static str, event_id: Option<&str>) -> Bytes {
    let mut body = serde_json::json!({
        "version": PROTOCOL_VERSION,
        "page": page,
        "revision": revision,
        "assets": [],
        "effects": [{ "kind": "remount", "reason": reason }],
    });
    if let (Some(event_id), Some(map)) = (event_id, body.as_object_mut()) {
        map.insert("event_id".to_string(), serde_json::json!(event_id));
    }
    Bytes::from(serde_json::to_vec(&body).expect("Livewire remount response JSON"))
}

/// 接入节点侧回推 lagged 信号：整条跨节点 push 无法完整投递时代替半份组装，
/// 浏览器按既有 livewire:realtime-lagged 事件感知丢失。
pub(crate) fn lagged_push_body(page: &str, revision: u64) -> Bytes {
    let body = serde_json::json!({
        "version": PROTOCOL_VERSION,
        "page": page,
        "revision": revision,
        "assets": [],
        "effects": [{ "kind": "event", "name": "livewire:realtime-lagged", "payload": {} }],
    });
    Bytes::from(serde_json::to_vec(&body).expect("Livewire lagged push JSON"))
}

pub(crate) fn upload_gone_body() -> Bytes {
    let body = serde_json::json!({ "error": { "code": "page_gone" } });
    Bytes::from(serde_json::to_vec(&body).expect("Livewire upload gone JSON"))
}

pub(crate) fn entropy_epoch() -> [u8; 8] {
    // 进程 epoch 只要求每次 boot 不同：复用 engine 熵源铸造一个随机 token，
    // 取其随机半段的前 8 字节。
    let token = LocalAddressing.mint().unwrap_or_default();
    let random = token.as_bytes();
    let start = random.len().saturating_sub(32);
    let mut epoch = [0u8; 8];
    for (slot, index) in epoch.iter_mut().zip(0usize..8usize) {
        let high = hex_nibble(random.get(start + index * 2).copied().unwrap_or(b'0')).unwrap_or(0);
        let low =
            hex_nibble(random.get(start + index * 2 + 1).copied().unwrap_or(b'0')).unwrap_or(0);
        *slot = high * 16 + low;
    }
    epoch
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remount_signal_echoes_the_triggering_event_id() {
        let body = gone_response_body("page-a", 7, Some("e1"));
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["event_id"], "e1");
        assert_eq!(value["page"], "page-a");
        assert_eq!(value["revision"], 7);
        assert_eq!(value["effects"][0]["kind"], "remount");
        assert_eq!(value["effects"][0]["reason"], "gone");
        let push = unavailable_response_body("page-a", 7, None);
        let value: serde_json::Value = serde_json::from_slice(&push).unwrap();
        assert!(value.get("event_id").is_none());
        assert_eq!(value["effects"][0]["reason"], "unavailable");
    }

    #[test]
    fn lagged_push_carries_a_client_visible_event_effect() {
        let body = lagged_push_body("page-a", 3);
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(value.get("event_id").is_none());
        assert_eq!(value["effects"][0]["kind"], "event");
        assert_eq!(value["effects"][0]["name"], "livewire:realtime-lagged");
    }
}
