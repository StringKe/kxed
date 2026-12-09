//! `ResidentRef` 的有界自动重试分类与指数退避调度，仅覆盖确定未被任何归属节点执行过的瞬态拒绝。

use crate::resident::actor::Envelope;
use crate::resident::error::ResidentCallError;
use crate::resident::jitter;
use crate::resident::settings::ResidentCallRetry;
use crate::resident::table::ResidentEnvelope;
use crate::resident::{Resident, ResidentId};
use kxed_utils::retry::BackoffPolicy;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::Instant;

/// 单次尝试的失败形态：`Retry` 原样交回未要求 `Clone` 的 `R::Call` 以供下一轮发送。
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

/// 单次 `call` 或 `notify` 的退避调度状态，尝试次数或截止时间任一耗尽即停止重试。
pub(super) struct Schedule<'a> {
    settings: ResidentCallRetry,
    entropy: Entropy<'a>,
    deadline: Instant,
    attempt: u32,
}

/// 延迟到首次发生重试时再计算哈希熵，避免成功热路径额外计算摘要。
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

    /// 下一轮退避将跨越截止时刻时直接放弃重试，避免因退避睡眠把错误掩盖为调用超时。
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

/// 框架仅自动重试 `Unavailable` 与 `Busy`；`Superseded` 需由业务决定是否重读状态，`Closed` 代表运行期已关闭。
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

/// 本地邮箱 `try_send` 拒绝时从退回的信封中取回尚未进入 actor 的 `R::Call`。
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
    let base = BackoffPolicy::new(retry.initial_backoff, retry.max_backoff)
        .raw_delay(attempt.saturating_sub(1))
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
        use crate::resident::settings::{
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
        use crate::resident::ResidentCtx;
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
            ResidentCallError::InvalidId(crate::resident::ResidentIdError::Empty),
        ] {
            assert!(
                !retried_by_framework(&error),
                "{error:?} must never be retried"
            );
        }
    }
}
