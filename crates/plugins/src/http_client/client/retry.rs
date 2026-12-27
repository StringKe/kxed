use super::HttpResponse;
use crate::http_client::HttpClientError;
use crate::http_client::pacer::CircuitPermit;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub(super) const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(30);

/// 第 `attempt` 次（1-indexed）失败后的指数退避上限：`base * 2^(attempt - 1)`，封顶于 [`MAX_RETRY_BACKOFF`]。
pub(super) fn retry_backoff_ceiling(base: Duration, attempt: u32) -> Duration {
    if base.is_zero() {
        return Duration::ZERO;
    }
    let shift = attempt.saturating_sub(1).min(30);
    base.saturating_mul(1_u32 << shift).min(MAX_RETRY_BACKOFF)
}

/// 带等抖动的有界指数退避：落在 `[ceiling / 2, ceiling]` 闭区间，防止下游恢复期惊群同时保留退避下界。
pub(super) fn jittered_backoff(base: Duration, attempt: u32, entropy: u64) -> Duration {
    let ceiling = retry_backoff_ceiling(base, attempt);
    let nanos = u64::try_from(ceiling.as_nanos()).unwrap_or(u64::MAX);
    if nanos <= 1 {
        return ceiling;
    }
    let half = nanos / 2;
    let span = nanos - half;
    Duration::from_nanos(half + (entropy % (span + 1)))
}

pub(super) fn retry_jitter_seed(attempt: u32) -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    RandomState::new().hash_one((seq, attempt))
}

pub(super) fn take_outbound(
    request: &mut Option<reqwest::Request>,
    last_attempt: bool,
    target: &str,
) -> Result<reqwest::Request, HttpClientError> {
    if last_attempt {
        request
            .take()
            .ok_or_else(|| HttpClientError::InvalidRequest {
                target: target.to_owned(),
                reason: "request already consumed".to_owned(),
            })
    } else {
        request
            .as_ref()
            .and_then(reqwest::Request::try_clone)
            .ok_or_else(|| HttpClientError::InvalidRequest {
                target: target.to_owned(),
                reason: "a streaming body cannot be replayed".to_owned(),
            })
    }
}

pub(super) fn settle_circuit_permit(
    permit: CircuitPermit,
    outcome: &Result<HttpResponse, HttpClientError>,
) {
    match outcome {
        Ok(resp) if resp.status().is_server_error() || resp.status().as_u16() == 429 => {
            permit.record_failure();
        }
        Ok(_) => permit.record_success(),
        Err(
            HttpClientError::Connect { .. }
            | HttpClientError::Timeout { .. }
            | HttpClientError::Transfer { .. }
            | HttpClientError::Busy { .. },
        ) => permit.record_failure(),
        Err(_) => permit.release(),
    }
}
