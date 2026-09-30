//! `ResidentRef::call` 的有界重试判据与退避。放置面在成员变化后需要一个收敛
//! 窗口，第一次冷激活必然撞上它；把这段窗口交给业务重写一遍是 framework 的
//! 失职，但重试判据必须窄到只覆盖「确定没被任何 owner 执行过」的结局。

use crate::actor::Envelope;
use crate::error::ResidentCallError;
use crate::settings::ResidentCallRetry;
use crate::table::ResidentEnvelope;
use crate::{Resident, ResidentId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::Instant;

/// 一次尝试的失败形态。`Retry` 必须把 `R::Call` 原样交回：`R::Call` 不要求
/// `Clone`，交不回来的路径也就没有第二次尝试可言。
pub(super) enum AttemptError<R: Resident> {
    Retry(ResidentCallError<R::Error>, R::Call),
    Final(ResidentCallError<R::Error>),
}

type CallError<R> = ResidentCallError<<R as Resident>::Error>;

impl<R: Resident> AttemptError<R> {
    pub(super) fn retryable(self) -> Result<(CallError<R>, R::Call), CallError<R>> {
        match self {
            Self::Retry(error, call) => Ok((error, call)),
            Self::Final(error) => Err(error),
        }
    }
}

/// 一次 `call` 或 `notify` 的退避进度，次数与 deadline 任一耗尽就不再重试。
pub(super) struct Schedule {
    settings: ResidentCallRetry,
    entropy: u64,
    deadline: Instant,
    attempt: u32,
}

impl Schedule {
    pub(super) fn new<R: Resident>(
        settings: ResidentCallRetry,
        id: &ResidentId,
        deadline: Instant,
    ) -> Self {
        Self {
            settings,
            entropy: entropy::<R>(id),
            deadline,
            attempt: 1,
        }
    }

    /// 下一次退避会越过 deadline 时同样放弃：绝不为了重试而让调用超时。
    pub(super) fn next(&mut self) -> Option<Duration> {
        if self.attempt >= self.settings.attempts {
            return None;
        }
        let backoff = backoff(&self.settings, self.attempt, self.entropy);
        if Instant::now() + backoff >= self.deadline {
            return None;
        }
        self.attempt += 1;
        Some(backoff)
    }
}

/// 可自动重试的全部结局：`Unavailable`（放置面还没收敛或没有可用 owner）与
/// `Busy`（容量或邮箱满，请求被就地拒绝）。这两类都证明本次调用没有进过任何
/// handler；`Timeout` / `Interrupted` / `ReplyUndeliverable` 的 owner 可能已经执行，其余都是终局。
fn is_retryable<E>(error: &ResidentCallError<E>) -> bool {
    matches!(
        error,
        ResidentCallError::Unavailable | ResidentCallError::Busy
    )
}

pub(super) fn classify<R: Resident>(
    error: ResidentCallError<R::Error>,
    call: R::Call,
) -> AttemptError<R> {
    if is_retryable(&error) {
        AttemptError::Retry(error, call)
    } else {
        AttemptError::Final(error)
    }
}

/// 本地邮箱拒绝时把 `R::Call` 从退回的 envelope 里取出来。`try_send` 的两个
/// 失败变体都原样归还被拒的值，所以这条路径确定没有 actor 见过它。
pub(super) fn recover_local<R: Resident>(
    error: ResidentCallError<R::Error>,
    rejected: ResidentEnvelope,
) -> AttemptError<R> {
    match rejected.downcast::<Envelope<R>>().map(|envelope| *envelope) {
        Ok(Envelope::Call(pending)) => AttemptError::Retry(error, pending.into_call()),
        Ok(Envelope::Notify { call, .. }) => AttemptError::Retry(error, call),
        _ => AttemptError::Final(error),
    }
}

/// 熵混入逐次调用序号：只取 key 的 digest 时，同一 key 的并发调用方会同刻退避、
/// 同刻重试。`rand` 不在依赖里，序号经 splitmix64 打散即可。
fn entropy<R: Resident>(id: &ResidentId) -> u64 {
    static CALL_SEQ: AtomicU64 = AtomicU64::new(0);
    let digest = id.digest::<R>();
    let base = u64::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    let mut z = CALL_SEQ
        .fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed)
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    base ^ (z ^ (z >> 31))
}

/// 指数退避加半程抖动：真正等待落在基数的 50% 到 100% 之间，被同一次视图变化
/// 唤醒的一批调用因此不会在同一毫秒再次一起撞上放置面。
fn backoff(retry: &ResidentCallRetry, attempt: u32, entropy: u64) -> Duration {
    let shift = attempt.saturating_sub(1).min(16);
    let base = retry
        .initial_backoff
        .saturating_mul(1u32 << shift)
        .min(retry.max_backoff);
    let mix = entropy.rotate_left(attempt % 64) ^ u64::from(attempt);
    let percent = 50 + (mix % 51);
    let nanos = u64::try_from(base.as_nanos()).unwrap_or(u64::MAX);
    Duration::from_nanos(nanos.saturating_mul(percent) / 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retry() -> ResidentCallRetry {
        ResidentCallRetry {
            attempts: 4,
            initial_backoff: Duration::from_millis(50),
            max_backoff: Duration::from_millis(400),
        }
    }

    #[test]
    fn backoff_grows_exponentially_and_never_exceeds_the_configured_ceiling() {
        let settings = retry();
        for entropy in [0, 7, u64::MAX] {
            let mut previous = Duration::ZERO;
            for attempt in 1..=6 {
                let waited = backoff(&settings, attempt, entropy);
                assert!(waited <= settings.max_backoff, "{attempt}: {waited:?}");
                assert!(
                    waited >= settings.initial_backoff / 2,
                    "{attempt}: {waited:?}"
                );
                if attempt <= 3 {
                    assert!(waited >= previous / 2);
                }
                previous = waited;
            }
        }
    }

    #[test]
    fn the_largest_schedule_waits_at_most_its_ceiling_and_stops_at_the_attempt_limit() {
        use crate::settings::{
            MAX_RESIDENT_CALL_ATTEMPTS, MAX_RESIDENT_CALL_INITIAL_BACKOFF,
            MAX_RESIDENT_CALL_MAX_BACKOFF,
        };
        let settings = ResidentCallRetry {
            attempts: MAX_RESIDENT_CALL_ATTEMPTS,
            initial_backoff: MAX_RESIDENT_CALL_INITIAL_BACKOFF,
            max_backoff: MAX_RESIDENT_CALL_MAX_BACKOFF,
        };
        for entropy in [0, 7, u64::MAX] {
            let mut schedule = Schedule {
                settings,
                entropy,
                deadline: Instant::now() + Duration::from_secs(24 * 60 * 60),
                attempt: 1,
            };
            let mut retries = 0;
            while let Some(waited) = schedule.next() {
                retries += 1;
                assert!(
                    waited <= MAX_RESIDENT_CALL_MAX_BACKOFF,
                    "{retries}: {waited:?}"
                );
                assert!(
                    waited >= MAX_RESIDENT_CALL_INITIAL_BACKOFF / 2,
                    "{retries}: {waited:?}"
                );
            }
            assert_eq!(retries, MAX_RESIDENT_CALL_ATTEMPTS - 1);
            assert_eq!(schedule.next(), None);
        }
    }

    #[test]
    fn concurrent_calls_on_one_key_do_not_share_retry_entropy() {
        use crate::{ResidentCtx, ResidentFuture};
        struct Room;
        impl Resident for Room {
            type Call = u8;
            type Reply = u8;
            type Error = String;
            const NAMESPACE: &'static str = "kxed.resident.tests.retry-entropy";
            const KIND: u16 = 40_787;
            const VERSION: u32 = 1;
            const MAX_ENCODED_CALL_BYTES: usize = 16;
            const MAX_ENCODED_REPLY_BYTES: usize = 16;
            const IDLE_TIMEOUT: Duration = Duration::ZERO;

            fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
                Box::pin(async { Ok(Room) })
            }

            fn handle<'a>(
                &'a mut self,
                call: u8,
                _ctx: &'a ResidentCtx,
            ) -> ResidentFuture<'a, Result<u8, String>> {
                Box::pin(async move { Ok(call) })
            }
        }
        let id = ResidentId::new("room-1").expect("valid id");
        let entropies: std::collections::HashSet<u64> =
            (0..32).map(|_| entropy::<Room>(&id)).collect();
        assert_eq!(entropies.len(), 32);
    }

    #[test]
    fn only_unavailable_and_busy_are_retryable() {
        assert!(is_retryable(&ResidentCallError::<u8>::Unavailable));
        assert!(is_retryable(&ResidentCallError::<u8>::Busy));
        for error in [
            ResidentCallError::Timeout,
            ResidentCallError::Interrupted,
            ResidentCallError::Superseded,
            ResidentCallError::Business(1u8),
            ResidentCallError::Activate(1u8),
            ResidentCallError::TooLarge,
            ResidentCallError::Codec,
            ResidentCallError::ReplyUndeliverable,
            ResidentCallError::NotRegistered,
            ResidentCallError::Closed,
            ResidentCallError::Panic,
        ] {
            assert!(!is_retryable(&error), "{error:?} must never be retried");
        }
    }
}
