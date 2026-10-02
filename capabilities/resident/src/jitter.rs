//! 重试退避的熵与半程抖动，`ResidentRef::call` 的有界重试与接管握手共用。`rand` 不在依赖里，序号经 splitmix64 打散。

use std::time::Duration;

const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// 放置 key digest 混入逐次序号：只取 digest 时，同一 key 的并发调用方或同一前任的一批 key 会同刻退避、同刻重试。
pub(crate) fn entropy(digest: &[u8; 16], seq: u64) -> u64 {
    let base = u64::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    let mut z = seq.wrapping_mul(GOLDEN_GAMMA).wrapping_add(GOLDEN_GAMMA);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    base ^ (z ^ (z >> 31))
}

/// 真正等待落在 `base` 的 50% 到 100% 之间，被同一次视图变化唤醒的一批重试因此不会在同一时刻再次一起撞上对端。
pub(crate) fn half_jitter(base: Duration, entropy: u64, attempt: u32) -> Duration {
    let mix = entropy.rotate_left(attempt % 64) ^ u64::from(attempt);
    let nanos = u64::try_from(base.as_nanos()).unwrap_or(u64::MAX);
    let half = nanos / 2;
    Duration::from_nanos(nanos - half + mix % (half + 1))
}
