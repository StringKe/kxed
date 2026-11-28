//! 接入节点合成的控制信号体：不经 owner engine 编码，直接拼 ServerMessage 的 JSON。

use bytes::Bytes;
use kxed_livecell::{LocalAddressing, PageAddressing, PROTOCOL_VERSION};

/// Missing 与 Gone 才产出 200 + Remount，其余失败保持 503 + Retry-After，不把转发失败转成重挂。
/// event_id 必须回显触发命令：浏览器靠它让在途命令失败，否则 remount 命令会被 CommandPump 的 active 守卫永久阻塞在队列里。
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
    Bytes::from(serde_json::to_vec(&body).expect("Livecell remount response JSON"))
}

/// recovery 关闭时死 page 的回执：没有重挂可走，带 `page_gone` 命令错误让浏览器停止重连并提示刷新。
pub(crate) fn expired_response_body(page: &str, revision: u64, event_id: &str) -> Bytes {
    command_error_body(
        page,
        revision,
        event_id,
        crate::livecell::error_response::PAGE_GONE_CODE,
        "the livecell page is no longer live",
    )
}

/// WebSocket 上不经 engine 编码的命令错误回执：回显 page、revision 与 event_id 才能通过浏览器的响应守卫并结算在途命令或 connect 握手。
pub(crate) fn command_error_body(
    page: &str,
    revision: u64,
    event_id: &str,
    code: &str,
    message: &str,
) -> Bytes {
    let body = serde_json::json!({
        "version": PROTOCOL_VERSION,
        "page": page,
        "revision": revision,
        "event_id": event_id,
        "assets": [],
        "effects": [],
        "error": {
            "code": code,
            "message": message,
            "operation_index": 0,
            "target": "$runtime",
        },
    });
    Bytes::from(serde_json::to_vec(&body).expect("Livecell command error JSON"))
}

/// 接入节点侧补发落后信号：整条跨节点 push 无法完整投递时代替半份组装，浏览器按 `topic_lagged` 重新拉取整页。
pub(crate) fn lagged_push_body(page: &str, revision: u64, event_id: &str) -> Bytes {
    command_error_body(
        page,
        revision,
        event_id,
        crate::livecell::error_response::TOPIC_LAGGED_CODE,
        "this page fell behind and its data is stale",
    )
}

pub(crate) fn upload_gone_body() -> Bytes {
    Bytes::from(crate::livecell::error_response::error_body(
        axum::http::StatusCode::NOT_FOUND,
        "Livecell page is gone".to_owned(),
        Some(crate::livecell::error_response::PAGE_GONE_CODE),
        None,
    ))
}

pub(crate) fn entropy_epoch() -> [u8; 8] {
    // 进程 epoch 只要求每次启动不同：复用 engine 熵源铸造随机 token 并取随机半段前 8 字节；熵源不可用时退回全零，调用方按同一进程处理。
    let token = LocalAddressing.mint().unwrap_or_default();
    let random = token.as_bytes();
    let start = random.len().saturating_sub(32);
    random
        .get(start..start + 16)
        .and_then(|digits| const_hex::decode_to_array(digits).ok())
        .unwrap_or_default()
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
    fn lagged_push_carries_a_client_visible_error_frame() {
        let body = lagged_push_body("page-a", 3, "e1");
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["event_id"], "e1");
        assert_eq!(value["error"]["code"], "topic_lagged");
        assert_eq!(value["page"], "page-a");
        assert_eq!(value["revision"], 3);
        assert!(value["effects"].as_array().unwrap().is_empty());
    }
}
