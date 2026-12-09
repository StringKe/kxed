//! 握手重试的抖动、最后探测时刻与截止时间约束。

use super::{claim_span, ClaimRound, ResidentSettings};
use crate::fabric::NodeId;
use crate::resident::jitter;
use std::time::Duration;
use tokio::time::Instant;

pub(super) const RETRY_BACKOFF: Duration = Duration::from_millis(120);
/// 握手退避的上限；前任让出之后至多再过这么久就有下一次探测。
const MAX_HANDSHAKE_BACKOFF: Duration = Duration::from_secs(1);

/// 同次再平衡中指向同一前任的不同 key 错开重试。
pub(super) fn backoff_entropy(claim: &ClaimRound, predecessor: NodeId) -> u64 {
    jitter::entropy(&claim.digest, claim.round ^ predecessor.0 as u64)
}

pub(super) fn backoff_ceiling(settings: &ResidentSettings) -> Duration {
    (claim_span(settings) / 4).min(MAX_HANDSHAKE_BACKOFF)
}

/// 指数增长加半程抖动，以接管跨度允许的 ceiling 为上限。
pub(super) fn handshake_backoff(entropy: u64, attempt: u32, ceiling: Duration) -> Duration {
    let base = kxed_utils::retry::BackoffPolicy::new(RETRY_BACKOFF.min(ceiling), ceiling)
        .raw_delay(attempt);
    jitter::half_jitter(base, entropy, attempt)
}

/// 为最后一次探测预留完整 release_timeout，并错开同批 key。
pub(super) fn last_probe_at(
    deadline: Instant,
    reserve: Duration,
    ceiling: Duration,
    entropy: u64,
) -> Option<Instant> {
    deadline
        .checked_sub(reserve)?
        .checked_sub(jitter::half_jitter(ceiling, entropy, 0))
}

pub(super) async fn back_off(deadline: Instant, last_probe: Option<Instant>, wanted: Duration) {
    let now = Instant::now();
    match last_probe {
        Some(last_probe) if now < last_probe && now + wanted > last_probe => {
            tokio::time::sleep_until(last_probe).await;
        }
        _ => sleep_bounded(deadline, wanted).await,
    }
}

pub(super) async fn sleep_bounded(deadline: Instant, wanted: Duration) {
    let bounded = wanted.min(deadline.saturating_duration_since(Instant::now()));
    if !bounded.is_zero() {
        tokio::time::sleep(bounded).await;
    }
}
