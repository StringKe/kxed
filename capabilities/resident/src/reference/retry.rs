//! `ResidentRef::call` 的有界重试判据与退避。放置面在成员变化后需要一个收敛
//! 窗口，第一次冷激活必然撞上它；把这段窗口交给业务重写一遍是 framework 的
//! 失职，但重试判据必须窄到只覆盖「确定没被任何 owner 执行过」的结局。

use crate::actor::Envelope;
use crate::error::ResidentCallError;
use crate::jitter;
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
pub(super) struct Schedule<'a> {
    settings: ResidentCallRetry,
    entropy: Entropy<'a>,
    deadline: Instant,
    attempt: u32,
}

/// 第一次退避时才取熵：绝大多数调用一次成功，不必为每次调用多算一遍 key digest。
enum Entropy<'a> {
    Deferred(&'a ResidentId, fn(&ResidentId) -> u64),
    Drawn(u64),
}

impl Entropy<'_> {
    fn get(&mut self) -> u64 {
        let value = match *self {
            Self::Deferred(id, draw) => draw(id),
            Self::Drawn(value) => value,
        };
        *self = Self::Drawn(value);
        value
    }
}

impl<'a> Schedule<'a> {
    pub(super) fn new<R: Resident>(
        settings: ResidentCallRetry,
        id: &'a ResidentId,
        deadline: Instant,
    ) -> Self {
        Self {
            settings,
            entropy: Entropy::Deferred(id, entropy::<R>),
            deadline,
            attempt: 1,
        }
    }

    /// 下一次退避会越过 deadline 时同样放弃：绝不为了重试而让调用超时。
    pub(super) fn next(&mut self) -> Option<Duration> {
        if self.attempt >= self.settings.max_attempts {
            return None;
        }
        let backoff = backoff(&self.settings, self.attempt, self.entropy.get());
        if Instant::now() + backoff >= self.deadline {
            return None;
        }
        self.attempt += 1;
        Some(backoff)
    }
}

/// 框架自动重试的结局只有 `Unavailable` 与 `Busy`，比 `class()` 为 `NotExecuted` 的集合窄：
/// `Superseded` 要业务决定是否先重读状态，`Closed` 是本进程停机，原地重发没有意义。
fn retried_by_framework<E>(error: &ResidentCallError<E>) -> bool {
    matches!(
        error,
        ResidentCallError::Unavailable | ResidentCallError::Busy
    )
}

pub(super) fn classify<R: Resident>(
    error: ResidentCallError<R::Error>,
    call: R::Call,
) -> AttemptError<R> {
    if retried_by_framework(&error) {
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

fn entropy<R: Resident>(id: &ResidentId) -> u64 {
    static CALL_SEQ: AtomicU64 = AtomicU64::new(0);
    jitter::entropy(&id.digest::<R>(), CALL_SEQ.fetch_add(1, Ordering::Relaxed))
}

fn backoff(retry: &ResidentCallRetry, attempt: u32, entropy: u64) -> Duration {
    let shift = attempt.saturating_sub(1).min(16);
    let base = retry
        .initial_backoff
        .saturating_mul(1u32 << shift)
        .min(retry.max_backoff);
    jitter::half_jitter(base, entropy, attempt)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retry() -> ResidentCallRetry {
        ResidentCallRetry {
            max_attempts: 4,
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
            max_attempts: MAX_RESIDENT_CALL_ATTEMPTS,
            initial_backoff: MAX_RESIDENT_CALL_INITIAL_BACKOFF,
            max_backoff: MAX_RESIDENT_CALL_MAX_BACKOFF,
        };
        for entropy in [0, 7, u64::MAX] {
            let mut schedule = Schedule {
                settings,
                entropy: Entropy::Drawn(entropy),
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
        use crate::ResidentCtx;
        struct Room;
        impl Resident for Room {
            type Call = u8;
            type Reply = u8;
            type Error = String;
            const NAME: &'static str = "kxed.resident.tests.retry-entropy";
            const KEY: u64 = 40_787;
            const MAX_ENCODED_CALL_BYTES: usize = 16;
            const MAX_ENCODED_REPLY_BYTES: usize = 16;
            const IDLE_TIMEOUT: Duration = Duration::ZERO;

            async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
                Ok(Room)
            }

            async fn handle(&mut self, call: u8, _ctx: &ResidentCtx) -> Result<u8, String> {
                Ok(call)
            }
        }
        let id = ResidentId::new("room-1").expect("valid id");
        let entropies: std::collections::HashSet<u64> =
            (0..32).map(|_| entropy::<Room>(&id)).collect();
        assert_eq!(entropies.len(), 32);
    }

    #[test]
    fn only_unavailable_and_busy_are_retried_by_the_framework() {
        assert!(retried_by_framework(&ResidentCallError::<u8>::Unavailable));
        assert!(retried_by_framework(&ResidentCallError::<u8>::Busy));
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
            ResidentCallError::InvalidId(crate::ResidentIdError::Empty),
        ] {
            assert!(
                !retried_by_framework(&error),
                "{error:?} must never be retried"
            );
        }
    }
}
