//! 单次实体激活的归属失效信号，供串行回调与后台异步任务同步中止对外副作用。

use crate::resident::placement::PlacementState;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::time::Instant;

/// 单次实体激活的归属观察令牌，经 [`crate::resident::ResidentCtx::ownership`] 获取。
/// 当实体停用、归属迁移或本地放置租约过期时立即翻转为失效态，业务持有的后台任务应据此中止外部连接与写入。
#[derive(Clone)]
pub struct OwnershipToken {
    receiver: watch::Receiver<bool>,
    lease: Option<LeaseBinding>,
}

/// 绑定冷激活时刻的租约代次，使冻结后恢复的进程无需等待 watch 循环即可直接按时钟感知归属丧失。
#[derive(Clone)]
struct LeaseBinding {
    placement: Arc<PlacementState>,
    generation: u64,
}

impl OwnershipToken {
    /// 非阻塞检查本次激活是否已失去归属。
    pub fn is_lost(&self) -> bool {
        *self.receiver.borrow()
            || self
                .lease
                .as_ref()
                .is_some_and(|lease| !lease.placement.lease_held(lease.generation, Instant::now()))
    }

    /// 异步等待直至本次激活失去归属；若调用时已失效则立即返回。
    pub async fn lost(&self) {
        let mut receiver = self.receiver.clone();
        loop {
            if self.is_lost() {
                return;
            }
            let Some(deadline) = self
                .lease
                .as_ref()
                .and_then(|lease| lease.placement.lease_deadline())
            else {
                let _ = receiver.wait_for(|lost| *lost).await;
                return;
            };
            tokio::select! {
                _ = receiver.wait_for(|lost| *lost) => return,
                _ = tokio::time::sleep_until(deadline) => {}
            }
        }
    }
}

/// 框架内部持有的归属撤销守卫，随本地表内 slot 同生共死。
pub(crate) struct OwnershipGuard {
    sender: watch::Sender<bool>,
}

impl OwnershipGuard {
    pub(crate) fn new() -> Self {
        let (sender, _receiver) = watch::channel(false);
        Self { sender }
    }

    #[cfg(test)]
    pub(crate) fn token(&self) -> OwnershipToken {
        OwnershipToken {
            receiver: self.sender.subscribe(),
            lease: None,
        }
    }

    pub(crate) fn leased_token(
        &self,
        placement: Arc<PlacementState>,
        generation: u64,
    ) -> OwnershipToken {
        OwnershipToken {
            receiver: self.sender.subscribe(),
            lease: Some(LeaseBinding {
                placement,
                generation,
            }),
        }
    }

    pub(crate) fn revoke(&self) {
        self.sender.send_replace(true);
    }
}

/// actor 主循环在每次执行业务回调前的归属快速校验包装，与业务持有的 [`OwnershipToken`] 共享同一判定逻辑。
#[derive(Clone)]
pub(crate) struct ActivationGuard {
    token: OwnershipToken,
}

impl ActivationGuard {
    pub(crate) fn new(token: OwnershipToken) -> Self {
        Self { token }
    }

    pub(crate) fn holds(&self) -> bool {
        !self.token.is_lost()
    }

    pub(crate) fn token(&self) -> OwnershipToken {
        self.token.clone()
    }
}

impl Drop for OwnershipGuard {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fabric::NodeId;
    use std::time::Duration;

    #[tokio::test]
    async fn a_token_reports_loss_before_and_after_awaiting() {
        let guard = OwnershipGuard::new();
        let token = guard.token();
        assert!(!token.is_lost());
        guard.revoke();
        assert!(token.is_lost());
        token.lost().await;
    }

    #[tokio::test]
    async fn dropping_the_guard_releases_every_waiter() {
        let guard = OwnershipGuard::new();
        let token = guard.token();
        let waiting = tokio::spawn(async move { token.lost().await });
        drop(guard);
        waiting
            .await
            .expect("waiter must complete once the guard is gone");
    }

    fn leased(ttl: Duration) -> (OwnershipGuard, Arc<PlacementState>, OwnershipToken) {
        let now = Instant::now();
        let placement = Arc::new(PlacementState::clustered(NodeId(1), now));
        placement.refresh_lease(now, ttl);
        let guard = OwnershipGuard::new();
        let token = guard.leased_token(placement.clone(), placement.lease_generation());
        (guard, placement, token)
    }

    /// 进程冻结恢复后在收到显式撤销前即可按时钟感知失效，且后续续约不会恢复该令牌。
    #[tokio::test(start_paused = true)]
    async fn an_expired_lease_is_lost_without_a_revoke() {
        let (_guard, placement, token) = leased(Duration::from_millis(500));
        tokio::time::advance(Duration::from_millis(400)).await;
        assert!(!token.is_lost());
        tokio::time::advance(Duration::from_millis(200)).await;
        assert!(token.is_lost());
        token.lost().await;
        placement.refresh_lease(Instant::now(), Duration::from_millis(500));
        assert!(token.is_lost());
    }

    #[tokio::test(start_paused = true)]
    async fn a_waiter_wakes_at_lease_expiry_and_keeps_waiting_while_renewed() {
        let (_guard, placement, token) = leased(Duration::from_millis(500));
        let waiter = tokio::spawn({
            let token = token.clone();
            async move { token.lost().await }
        });
        for _ in 0..5 {
            tokio::time::advance(Duration::from_millis(100)).await;
            placement.refresh_lease(Instant::now(), Duration::from_millis(500));
        }
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());
        tokio::time::advance(Duration::from_millis(600)).await;
        waiter
            .await
            .expect("waiter must complete once the lease expires");
    }
}
