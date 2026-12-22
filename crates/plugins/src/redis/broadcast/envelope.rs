//! 广播消息信封编解码：在保留 `redis-cli` 可读性的同时支持任意二进制载荷与 `skip_self` 过滤。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const HEADER_PREFIX: &[u8] = b"KXBC1:";
const SENDER_BYTES: usize = 16;
const SENDER_HEX_LEN: usize = SENDER_BYTES * 2;
const HEADER_LEN: usize = HEADER_PREFIX.len() + SENDER_HEX_LEN + 1;

static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

/// 标识单个 [`BroadcastBus`](super::BroadcastBus) 实例的 128 位唯一发送者 ID。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct SenderId([u8; SENDER_BYTES]);

impl SenderId {
    /// 基于 PID、纳秒时间戳与进程内单调序号生成无碰撞实例 ID，确保同进程多句柄与跨进程均唯一。
    pub(super) fn generate() -> Self {
        let pid = u64::from(std::process::id());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let seq = NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed);
        let high = splitmix64((pid << 32) ^ (nanos as u64) ^ seq.rotate_left(17));
        let low = splitmix64(((nanos >> 64) as u64) ^ seq ^ 0x9e37_79b9_7f4a_7c15);
        let mut bytes = [0_u8; SENDER_BYTES];
        bytes[..8].copy_from_slice(&high.to_be_bytes());
        bytes[8..].copy_from_slice(&low.to_be_bytes());
        Self(bytes)
    }

    pub(super) fn to_hex(self) -> String {
        const_hex::encode(self.0)
    }

    fn from_hex(hex: &[u8]) -> Option<Self> {
        let mut out = [0_u8; SENDER_BYTES];
        const_hex::decode_to_slice(hex, &mut out).ok()?;
        Some(Self(out))
    }
}

/// 将发送者 ID 与业务载荷打包为 `KXBC1:<32-hex>:<payload>` 线格式。
pub(super) fn encode_envelope(sender: SenderId, payload: &[u8]) -> Vec<u8> {
    let hex = sender.to_hex();
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(HEADER_PREFIX);
    out.extend_from_slice(hex.as_bytes());
    out.push(b':');
    out.extend_from_slice(payload);
    out
}

/// 解析信封；若来源是未加信封的外部发布者（如 `redis-cli`），返回 `(None, raw)`。
pub(super) fn decode_envelope(raw: &[u8]) -> (Option<SenderId>, &[u8]) {
    if raw.len() < HEADER_LEN || !raw.starts_with(HEADER_PREFIX) || raw[HEADER_LEN - 1] != b':' {
        return (None, raw);
    }
    let hex_start = HEADER_PREFIX.len();
    let hex_end = hex_start + SENDER_HEX_LEN;
    match SenderId::from_hex(&raw[hex_start..hex_end]) {
        Some(sender) => (Some(sender), &raw[HEADER_LEN..]),
        None => (None, raw),
    }
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}
