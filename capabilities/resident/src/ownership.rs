//! 归属失效信号。`deactivate` 不足以收口业务自驱的外部 IO：它排在 actor 串
//! 行 loop 里当前 `handle` 之后，受 `deactivate_timeout` 约束超时即被 drop，
//! 而 `activate` 里 `tokio::spawn` 出去的读循环根本不在这条路径上。

use crate::placement::PlacementState;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::time::Instant;

/// 业务侧的归属失效信号，从 [`crate::ResidentCtx::ownership`] 取得；翻真表示
/// 本次激活已不再持有该实体的归属，业务必须立刻停止一切对外副作用。
/// 语义与用法见 `docs/RESIDENT.md` 的归属失效小节。
#[derive(Clone)]
pub struct OwnershipToken {
    receiver: watch::Receiver<bool>,
    lease: Option<LeaseBinding>,
}

/// 冷激活时刻的租约代次。冻结的进程收不到撤销信号，恢复运行时唯一已经变化的事实是租约到期，
/// token 直接按时钟判定，不等 watch loop 下一轮 tick 撤销。
#[derive(Clone)]
struct LeaseBinding {
    placement: Arc<PlacementState>,
    generation: u64,
}

impl OwnershipToken {
    /// 非阻塞轮询；供业务在每次对外副作用之前自检。
    pub fn is_lost(&self) -> bool {
        *self.receiver.borrow()
            || self
                .lease
                .as_ref()
                .is_some_and(|lease| !lease.placement.lease_held(lease.generation, Instant::now()))
    }

    /// 等待归属失效，已失效时立即返回；业务的读循环 `tokio::select!` 在它上
    /// 面，与 socket 读取竞争。发送端随 slot 被 drop 时 `wait_for` 返回 Err，
    /// 此处同样当作已失效——guard 的 `Drop` 先写过 true，不能永久挂起。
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

/// 一次激活的归属持有凭证，与 slot 同生命周期；只有框架能撤销它。
pub(crate) struct OwnershipGuard {
    sender: watch::Sender<bool>,
}

impl OwnershipGuard {
    pub(crate) fn new() -> Self {
        let (sender, _receiver) = watch::channel(false);
        Self { sender }
    }

    /// 只看撤销信号的 token，供不涉及放置的单元测试构造上下文。
    #[cfg(test)]
    pub(crate) fn token(&self) -> OwnershipToken {
        OwnershipToken {
            receiver: self.sender.subscribe(),
            lease: None,
        }
    }

    /// 绑定冷激活时刻租约代次的 token：租约到期或中途失效过都算失去归属。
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

    /// 幂等；`send_replace` 在没有接收端时也写入，业务随后 clone 出的 token
    /// 仍然读到已失效。
    pub(crate) fn revoke(&self) {
        self.sender.send_replace(true);
    }
}

/// 「本次激活现在是否还能执行业务回调」的热路径自检，与交给业务的 token 同一判定：
/// 一次 watch borrow 加两次原子读，不重算 HRW，放置判定仍然只由 `route()` 与 `locate_*` 做。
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

/// actor 任务被 runtime 丢弃、或 slot 被移除而没走任何显式撤销路径时的兜底：
/// 凭证消失即归属失效，业务不会永久等在 `lost()` 上。
impl Drop for OwnershipGuard {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_fabric::NodeId;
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

    /// 冻结后恢复的进程在任何撤销信号之前就读到失效，也不会因为随后的续约翻案。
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
