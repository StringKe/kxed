//! 服务端推送的长连接（带身份的 SSE 与 `channels()` 连接）共用的身份复查：推送与空闲期间都按同一节奏
//! 经 `IdentityRevalidation` 以 `Initiator::Server` 复查，不延长闲置期限。

use crate::{AppCtx, AppErr};
use kxed_core::access::{IdentityRevalidation, Initiator};
use kxed_core::Identity;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::{Interval, MissedTickBehavior};

/// 与 Livecell 服务端推送同一节流：高频推送不把认证存储压成热点，登出与撤销最迟在下一个间隔生效。
pub(crate) const REVALIDATE_INTERVAL: Duration = Duration::from_secs(1);

/// 认证存储连续这么多次复查不可用才结束连接：秒级抖动不把全部长连接同时断开，再让重连集中读存储。
pub(crate) const UNAVAILABLE_GRACE_CHECKS: u32 = 3;

/// 建立时 primary guard 的身份、认证 plugin 发布的复查入口、上一次读存储的时刻与连续不可用次数。
pub(crate) struct Credential {
    identity: Arc<Identity>,
    revalidation: Option<Arc<IdentityRevalidation>>,
    last: Option<Instant>,
    unavailable: u32,
}

impl Credential {
    /// 匿名连接返回 `None`，不复查。
    pub(crate) fn of(ctx: &AppCtx) -> Option<Self> {
        ctx.identity().map(|identity| Self {
            identity,
            revalidation: ctx.state::<IdentityRevalidation>(),
            last: None,
            unavailable: 0,
        })
    }

    /// 推送前调用：间隔内只查凭据本地过期，到期才读认证存储。
    pub(crate) async fn check(&mut self) -> Result<(), AppErr> {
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
    pub(crate) async fn refresh(&mut self) -> Result<(), AppErr> {
        self.unexpired()?;
        if self.identity.auth_session().is_none() {
            return Ok(());
        }
        self.last = Some(Instant::now());
        let Some(revalidation) = &self.revalidation else {
            return Err(AppErr::authentication_unavailable());
        };
        match revalidation
            .still_valid(self.identity.clone(), Initiator::Server)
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

    fn unexpired(&self) -> Result<(), AppErr> {
        if self.identity.is_expired_at(kxed_core::clock::now()) {
            return Err(AppErr::unauthorized());
        }
        Ok(())
    }
}

/// 第一次在一个间隔之后到点；处理慢了不补发积压的 tick。
pub(crate) fn idle_ticks() -> Interval {
    let mut ticks = tokio::time::interval_at(
        tokio::time::Instant::now() + REVALIDATE_INTERVAL,
        REVALIDATE_INTERVAL,
    );
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticks
}
