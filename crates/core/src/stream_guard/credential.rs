//! 服务端推送的长连接（带身份的 SSE、流式 procedure 与 `Socket` 连接）共用的身份复查：推送与空闲期间都按同一节奏经 `IdentityRevalidation` 以 `Initiator::Server` 复查，不延长闲置期限。

use crate::auth::{IdentityRevalidation, Initiator};
use crate::{AppCtx, AppErr, Identity};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::time::{Interval, MissedTickBehavior};

/// 与 Livecell 服务端推送同一节流：高频推送不把认证存储压成热点，登出与撤销最迟在下一个间隔生效。
pub const REVALIDATE_INTERVAL: Duration = Duration::from_secs(1);

/// 认证存储连续这么多次复查不可用才结束连接：秒级抖动不把全部长连接同时断开，再让重连集中读存储。
pub const UNAVAILABLE_GRACE_CHECKS: u32 = 3;

/// 建立时 primary guard 的身份、认证 plugin 发布的复查入口、上一次读存储的时刻与连续不可用次数。
#[doc(hidden)]
pub struct Credential {
    identity: Arc<Identity>,
    revalidation: Option<Arc<IdentityRevalidation>>,
    last: Option<Instant>,
    unavailable: u32,
}

impl Credential {
    /// 匿名连接返回 `None`，不复查。
    pub fn of(ctx: &AppCtx) -> Option<Self> {
        ctx.identity()
            .map(|identity| Self::for_identity(ctx, identity))
    }

    /// 身份不在 ctx 的请求上下文里时使用：Tauri 本机执行的身份由 `IdentityResolution` 取得，嵌入进程的 ctx 没有请求。
    pub fn for_identity(ctx: &AppCtx, identity: Arc<Identity>) -> Self {
        let check = IdentityRevalidation::for_context(ctx, &identity);
        Self::with_revalidation(identity, check)
    }

    /// 宿主只持有连接（`Ws`）时使用，复查入口取自同一份 AppState。
    pub fn with_revalidation(
        identity: Arc<Identity>,
        revalidation: Option<Arc<IdentityRevalidation>>,
    ) -> Self {
        Self {
            identity,
            revalidation,
            last: None,
            unavailable: 0,
        }
    }

    /// 用户在连接上有操作时调用：与 [`Credential::refresh`] 同一判定，但以 `Initiator::Client` 复查，延长闲置期限。
    pub async fn record_activity(&mut self) -> Result<(), AppErr> {
        self.revalidate(Initiator::Client).await
    }

    /// 推送前调用：间隔内只查凭据本地过期，到期才读认证存储。
    pub async fn check(&mut self) -> Result<(), AppErr> {
        let recent = self
            .last
            .is_some_and(|last| last.elapsed() < REVALIDATE_INTERVAL);
        if recent {
            return self.unexpired();
        }
        self.refresh().await
    }

    /// 空闲计时到点时调用：不看节流直接复查，没有推送的连接也在一个间隔内发现登出、撤销与闲置到期。
    /// 明确失效立即返回 401；存储不可用在连续 `UNAVAILABLE_GRACE_CHECKS` 次之前放行，之后返回 503。
    pub async fn refresh(&mut self) -> Result<(), AppErr> {
        self.revalidate(Initiator::Server).await
    }

    async fn revalidate(&mut self, initiator: Initiator) -> Result<(), AppErr> {
        self.unexpired()?;
        self.last = Some(Instant::now());
        let Some(revalidation) = &self.revalidation else {
            if self.identity.auth_session().is_none() {
                return Ok(());
            }
            return Err(AppErr::authentication_unavailable());
        };
        match revalidation
            .still_valid(self.identity.clone(), initiator)
            .await
        {
            Some(true) => {
                self.unavailable = 0;
                Ok(())
            }
            Some(false) => Err(AppErr::unauthorized()),
            None => {
                self.unavailable += 1;
                if self.unavailable < UNAVAILABLE_GRACE_CHECKS {
                    return Ok(());
                }
                Err(AppErr::authentication_unavailable())
            }
        }
    }

    pub(super) fn session(&self) -> Option<&str> {
        self.identity.auth_session()
    }

    fn unexpired(&self) -> Result<(), AppErr> {
        if self.identity.is_expired_at(crate::clock::now()) {
            return Err(AppErr::unauthorized());
        }
        Ok(())
    }
}

/// 相位按认证会话（匿名连接按空键）散列到 `[0, REVALIDATE_INTERVAL)`：不同会话的 tick 均匀错开，集中重连不在同一毫秒读存储；
/// 同一会话的连接落在同一时刻，由 `AuthPlugin` 把它们合并成一次读取。第一次在一个间隔内到点，处理慢了跳过积压的 tick 以保持相位。
#[doc(hidden)]
pub fn idle_ticks(credential: Option<&Credential>) -> Interval {
    let session = credential.and_then(Credential::session);
    let mut ticks = tokio::time::interval_at(next_phase(session), REVALIDATE_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    ticks
}

fn next_phase(session: Option<&str>) -> tokio::time::Instant {
    static ANCHOR: OnceLock<tokio::time::Instant> = OnceLock::new();
    let period = REVALIDATE_INTERVAL.as_nanos() as u64;
    let mut hasher = DefaultHasher::new();
    session.hash(&mut hasher);
    let phase = hasher.finish() % period;
    let now = tokio::time::Instant::now();
    let anchor = *ANCHOR.get_or_init(|| now);
    let elapsed = now.saturating_duration_since(anchor).as_nanos() as u64 % period;
    let wait = (phase + period - elapsed) % period;
    now + Duration::from_nanos(if wait == 0 { period } else { wait })
}

#[cfg(test)]
mod tests {
    use super::{REVALIDATE_INTERVAL, idle_ticks, next_phase};

    #[tokio::test(start_paused = true)]
    async fn one_session_shares_a_phase_and_sessions_spread_within_an_interval() {
        let now = tokio::time::Instant::now();
        let first = next_phase(Some("session-a"));
        tokio::time::advance(REVALIDATE_INTERVAL / 3).await;
        let later = next_phase(Some("session-a"));
        assert!(first > now && first <= now + REVALIDATE_INTERVAL);
        assert!(later == first || later == first + REVALIDATE_INTERVAL);
        let phases: std::collections::BTreeSet<_> = (0..16)
            .map(|index| next_phase(Some(&format!("session-{index}"))))
            .collect();
        assert!(phases.len() > 8);
    }

    /// 连接忙过几个间隔后，积压期间到点的复查合成一次、在回到循环时立即执行，之后的复查仍落在原相位。
    #[tokio::test(start_paused = true)]
    async fn a_backlog_runs_one_check_at_once_and_keeps_the_phase() {
        let mut ticks = idle_ticks(None);
        let first = ticks.tick().await;
        tokio::time::advance(REVALIDATE_INTERVAL * 5 / 2).await;
        let polled = tokio::time::Instant::now();
        let late = ticks.tick().await;
        assert_eq!(
            tokio::time::Instant::now(),
            polled,
            "the missed check runs without waiting"
        );
        assert_eq!(late, first + REVALIDATE_INTERVAL);
        assert_eq!(ticks.tick().await, first + REVALIDATE_INTERVAL * 3);
    }
}
