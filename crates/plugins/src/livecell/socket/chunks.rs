use crate::livecell::mesh::MAX_MESH_PAYLOAD;
use crate::livecell::reject_app_error;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::{AppErr, Reject, Ws};
use kxed_livecell::LivecellRuntime;
use serde::Serialize;
use std::ops::ControlFlow;

/// 原始字节按 3 的倍数切分，除末块外每块 base64 都不带 `=` 填充，编码后 32 KiB。
const CHUNK_BYTES: usize = 24 * 1024;

/// 本地路径的单帧早退阈值：浏览器侧 WS 帧上限。host 的 WebSocket 面按同一个值截断收发，超过它的整帧会在写出前就被拒。
pub(crate) const LOCAL_THRESHOLD: usize = 64 * 1024;
/// 代理路径的单帧早退阈值：owner 产出的每一帧都必须塞得进一个 mesh payload，留出 header 与分帧余量，接入节点原样转发即可，无需二次分块。
pub(crate) const PROXY_THRESHOLD: usize = MAX_MESH_PAYLOAD - 2048;

#[derive(Serialize)]
struct ChunkFrame<'a> {
    #[serde(rename = "$kxed")]
    marker: &'static str,
    id: &'a str,
    index: usize,
    total: usize,
    encoding: &'static str,
    data: String,
}

pub(super) fn capacity(max_chunks: usize) -> usize {
    CHUNK_BYTES.saturating_mul(max_chunks)
}

pub(super) fn frames(json: String, max_chunks: usize) -> Result<Vec<String>, usize> {
    frames_with(LOCAL_THRESHOLD, json, max_chunks)
}

pub(crate) fn frames_with(
    threshold: usize,
    json: String,
    max_chunks: usize,
) -> Result<Vec<String>, usize> {
    if json.len() <= threshold {
        return (max_chunks > 0).then_some(vec![json]).ok_or(0);
    }
    let id = format!(
        "{:016x}-{:x}",
        kxed_livecell::content_hash(&json),
        json.len()
    );
    let total = json.len().div_ceil(CHUNK_BYTES);
    if total > max_chunks {
        return Err(total);
    }
    Ok(json
        .as_bytes()
        .chunks(CHUNK_BYTES)
        .enumerate()
        .map(|(index, data)| {
            let frame = ChunkFrame {
                marker: "chunk",
                id: &id,
                index,
                total,
                encoding: "base64",
                data: STANDARD.encode(data),
            };
            let frame = serde_json::to_string(&frame).expect("Livecell chunk frame serialization");
            debug_assert!(frame.len() <= LOCAL_THRESHOLD);
            frame
        })
        .collect())
}

/// 浏览器已断开（Closed/PeerDead）时写失败是连接的正常结束：以 Break 交给调用方回 Ok，不回 503，也不让 host 计入 protocol busy。
pub(super) fn written(result: Result<(), Reject>) -> Result<ControlFlow<()>, AppErr> {
    match result {
        Ok(()) => Ok(ControlFlow::Continue(())),
        Err(Reject::Closed | Reject::PeerDead) => Ok(ControlFlow::Break(())),
        Err(reject) => Err(reject_app_error(reject)),
    }
}

/// 代理路径只关心整条回复是否写到了浏览器：浏览器已断开与写失败同样结束帧循环。
pub(super) fn delivered(result: Result<ControlFlow<()>, AppErr>) -> bool {
    matches!(result, Ok(ControlFlow::Continue(())))
}

pub(super) async fn write_frames(
    socket: &Ws,
    frames: Vec<String>,
) -> Result<ControlFlow<()>, AppErr> {
    for frame in frames {
        if written(socket.send_text_wait(frame).await)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    }
    Ok(ControlFlow::Continue(()))
}

/// 命令帧一到就确认，早于身份复查与执行：慢认证存储与慢 handler 都不会被浏览器误判为半开 socket。
pub(super) async fn send_ack(socket: &Ws, event_id: &str) -> Result<ControlFlow<()>, AppErr> {
    let flow = write_frames(socket, vec![kxed_livecell::command_ack_frame(event_id)]).await?;
    if flow.is_continue() {
        // 让出当前 poll，使同 task 的 ws_writer 立即把 ack 刷进 socket，避免紧随的命令阻塞 ack。
        tokio::task::yield_now().await;
    }
    Ok(flow)
}

/// 探活帧只证明浏览器到本节点这一跳可达：回确认即止，不复查身份、不刷新连接、不转发给 owner。
pub(super) async fn answer_probe(
    socket: &Ws,
    frame: &[u8],
) -> Option<Result<ControlFlow<()>, AppErr>> {
    let id = probe_id(frame)?;
    Some(send_ack(socket, &id).await)
}

/// 每条命令帧都先经过这里：不含 `"$kxed"` 键名的帧不可能是探活帧，跳过整帧 JSON 解析。
/// 命令帧里几乎没有 `$`，先用 u8 切片的 memchr 快路径排除，不对每个偏移比较整段标记。
fn probe_id(frame: &[u8]) -> Option<String> {
    const MARKER: &[u8] = b"\"$kxed\"";
    if !frame.contains(&b'$') {
        return None;
    }
    frame
        .windows(MARKER.len())
        .any(|window| window == MARKER)
        .then(|| kxed_livecell::probe_frame_id(frame))?
}

/// 写出接入节点合成或 owner 产出的 JSON 体：调用方所在回合已复查过身份，这里只写帧。
pub(super) async fn send_body(
    socket: &Ws,
    runtime: &LivecellRuntime,
    body: &[u8],
) -> Result<ControlFlow<()>, AppErr> {
    let Ok(json) = String::from_utf8(body.to_vec()) else {
        return Err(AppErr::invariant("Livecell proxy frame is not UTF-8"));
    };
    let frames = frames_with(PROXY_THRESHOLD, json, runtime.config().max_websocket_chunks)
        .map_err(|total| {
            AppErr::new(
                kxed_core::http::StatusCode::PAYLOAD_TOO_LARGE,
                format!("Livecell proxy response requires {total} WebSocket chunks"),
            )
        })?;
    write_frames(socket, frames).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_json_is_split_into_bounded_reassemblable_frames() {
        let original = serde_json::json!({"html": "页面".repeat(30_000)}).to_string();
        let frames = frames(original.clone(), kxed_livecell::MAX_BROWSER_RESPONSE_CHUNKS).unwrap();
        assert!(frames.len() > 1);
        let mut decoded = Vec::new();
        for frame in frames {
            assert!(frame.len() <= LOCAL_THRESHOLD);
            let value: serde_json::Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(value["encoding"], "base64");
            let data = value["data"].as_str().unwrap();
            decoded.extend(STANDARD.decode(data).unwrap());
        }
        assert_eq!(String::from_utf8(decoded).unwrap(), original);
    }

    #[test]
    fn only_frames_naming_the_control_key_are_answered_as_probes() {
        assert_eq!(
            probe_id(br#"{"$kxed":"ping","id":"p-1"}"#).as_deref(),
            Some("p-1")
        );
        assert_eq!(
            probe_id(br#"{"id":"p-1","$kxed":"ping"}"#).as_deref(),
            Some("p-1")
        );
        assert_eq!(probe_id(br#"{"$kxed":"ack","id":"p-1"}"#), None);
        let command =
            serde_json::json!({"kind": "event", "event_id": "e-1", "payload": {"id": "x"}});
        assert_eq!(probe_id(command.to_string().as_bytes()), None);
    }

    #[test]
    fn a_departed_browser_ends_the_connection_instead_of_reporting_overload() {
        for gone in [Reject::Closed, Reject::PeerDead] {
            assert!(matches!(written(Err(gone)), Ok(ControlFlow::Break(()))));
        }
        assert!(matches!(written(Ok(())), Ok(ControlFlow::Continue(()))));
        let busy = written(Err(Reject::Busy)).unwrap_err();
        assert_eq!(
            busy.status(),
            kxed_core::http::StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn base64_frames_cost_a_third_more_than_the_raw_chunk() {
        let original = "y".repeat(CHUNK_BYTES * 3);
        let frames = frames(original, kxed_livecell::MAX_BROWSER_RESPONSE_CHUNKS).unwrap();
        assert_eq!(frames.len(), 3);
        for frame in &frames {
            let value: serde_json::Value = serde_json::from_str(frame).unwrap();
            let data = value["data"].as_str().unwrap();
            assert_eq!(data.len(), CHUNK_BYTES / 3 * 4);
            assert!(!data.contains('='));
        }
    }

    #[test]
    fn rejects_more_chunks_than_the_browser_can_reassemble() {
        // 早退阈值是 LOCAL_THRESHOLD 而非 capacity(max_chunks)：只要能塞进单个 WS 帧就直接不分块发送，所以要触发 Err 必须先越过这个阈值再谈 max_chunks。
        let original = "x".repeat(LOCAL_THRESHOLD + 1);
        assert_eq!(frames(original, 2), Err(3));
        assert_eq!(
            capacity(kxed_livecell::MAX_BROWSER_RESPONSE_CHUNKS),
            kxed_livecell::DEFAULT_MAX_RESPONSE_BYTES
        );
    }

    #[test]
    fn proxy_threshold_keeps_every_frame_inside_one_fabric_payload() {
        // 代理路径以 MAX_MESH_PAYLOAD - 2048 为早退阈值：单帧与分块帧都塞得进一个 mesh payload，接入节点才能作为纯字节管道原样转发。
        let original = "x".repeat(PROXY_THRESHOLD + 1);
        let frames = frames_with(PROXY_THRESHOLD, original, 16).unwrap();
        assert!(frames.len() > 1);
        for frame in &frames {
            assert!(frame.len() <= MAX_MESH_PAYLOAD);
        }
        let single = frames_with(PROXY_THRESHOLD, "x".repeat(PROXY_THRESHOLD), 16).unwrap();
        assert_eq!(single.len(), 1);
        assert!(single[0].len() <= MAX_MESH_PAYLOAD);
    }
}
