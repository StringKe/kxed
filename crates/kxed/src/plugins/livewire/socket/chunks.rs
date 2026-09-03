use serde::Serialize;

const CHUNK_BYTES: usize = 24 * 1024;

/// 本地路径的单帧早退阈值：浏览器侧 WS 帧上限。
pub(crate) const LOCAL_THRESHOLD: usize = crate::protocol::http::MAX_WEBSOCKET_PAYLOAD;
/// 代理路径的单帧早退阈值：owner 产出的每一帧都必须塞得进一个 fabric payload，
/// 留出 metadata 与分帧余量，接入节点原样转发即可，无需二次分块。
pub(crate) const PROXY_THRESHOLD: usize = kxed_fabric::MAX_PAYLOAD - 2048;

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
        kxed_livewire::content_hash(&json),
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
                encoding: "hex",
                data: encode_hex(data),
            };
            let frame = serde_json::to_string(&frame).expect("Livewire chunk frame serialization");
            debug_assert!(frame.len() <= crate::protocol::http::MAX_WEBSOCKET_PAYLOAD);
            frame
        })
        .collect())
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 15) as usize] as char);
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_json_is_split_into_bounded_reassemblable_frames() {
        let original = serde_json::json!({"html": "页面".repeat(30_000)}).to_string();
        let frames = frames(original.clone(), kxed_livewire::MAX_BROWSER_RESPONSE_CHUNKS).unwrap();
        assert!(frames.len() > 1);
        let mut decoded = Vec::new();
        for frame in frames {
            assert!(frame.len() <= crate::protocol::http::MAX_WEBSOCKET_PAYLOAD);
            let value: serde_json::Value = serde_json::from_str(&frame).unwrap();
            let data = value["data"].as_str().unwrap().as_bytes();
            for pair in data.as_chunks::<2>().0 {
                let digits = std::str::from_utf8(pair).unwrap();
                decoded.push(u8::from_str_radix(digits, 16).unwrap());
            }
        }
        assert_eq!(String::from_utf8(decoded).unwrap(), original);
    }

    #[test]
    fn rejects_more_chunks_than_the_browser_can_reassemble() {
        // 早退阈值是 MAX_WEBSOCKET_PAYLOAD 而非 capacity(max_chunks)：只要能塞进单个
        // WS 帧就直接不分块发送，所以要触发 Err 必须先越过这个阈值再谈 max_chunks。
        let original = "x".repeat(crate::protocol::http::MAX_WEBSOCKET_PAYLOAD + 1);
        assert_eq!(frames(original, 2), Err(3));
        assert_eq!(
            capacity(kxed_livewire::MAX_BROWSER_RESPONSE_CHUNKS),
            kxed_livewire::DEFAULT_MAX_RESPONSE_BYTES
        );
    }

    #[test]
    fn proxy_threshold_keeps_every_frame_inside_one_fabric_payload() {
        // 代理路径以 MAX_PAYLOAD - 2048 为早退阈值：单帧与分块帧都塞得进
        // 一个 fabric payload，接入节点才能作为纯字节管道原样转发。
        let original = "x".repeat(PROXY_THRESHOLD + 1);
        let frames = frames_with(PROXY_THRESHOLD, original, 16).unwrap();
        assert!(frames.len() > 1);
        for frame in &frames {
            assert!(frame.len() <= kxed_fabric::MAX_PAYLOAD);
        }
        let single = frames_with(PROXY_THRESHOLD, "x".repeat(PROXY_THRESHOLD), 16).unwrap();
        assert_eq!(single.len(), 1);
        assert!(single[0].len() <= kxed_fabric::MAX_PAYLOAD);
    }
}
