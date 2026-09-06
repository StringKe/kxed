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
}

impl OwnershipToken {
    /// 非阻塞轮询；供 handler 在做外部副作用之前快速自检。
    pub fn is_lost(&self) -> bool {
        *self.receiver.borrow()
    }

    /// 等待归属失效，已失效时立即返回；业务的读循环 `tokio::select!` 在它上
    /// 面，与 socket 读取竞争。发送端随 slot 被 drop 时 `wait_for` 返回 Err，
    /// 此处同样当作已失效——guard 的 `Drop` 先写过 true，不能永久挂起。
    pub async fn lost(&self) {
        let mut receiver = self.receiver.clone();
        let _ = receiver.wait_for(|lost| *lost).await;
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

    pub(crate) fn token(&self) -> OwnershipToken {
        OwnershipToken {
            receiver: self.sender.subscribe(),
        }
    }

    /// 幂等；`send_replace` 在没有接收端时也写入，业务随后 clone 出的 token
    /// 仍然读到已失效。
    pub(crate) fn revoke(&self) {
        self.sender.send_replace(true);
    }
}

/// 「本次激活现在是否还能执行业务回调」的热路径自检。`OwnershipToken` 只覆盖
/// 有信号可达的让出（relocate、shutdown、sweep），冻结的进程收不到任何信号，
/// 唯一还会自然变化的事实是租约，因此两者必须一起看。
#[derive(Clone)]
pub(crate) struct ActivationGuard {
    token: OwnershipToken,
    placement: Arc<PlacementState>,
    /// 冷激活时刻的租约代次。租约失效后再续约会让 `valid()` 重新为真，但那已经
    /// 是下一代归属：失效期间别的进程可能接管过，本次激活的内存状态作废。
    lease_generation: u64,
}

impl ActivationGuard {
    pub(crate) fn new(
        token: OwnershipToken,
        placement: Arc<PlacementState>,
        lease_generation: u64,
    ) -> Self {
        Self {
            token,
            placement,
            lease_generation,
        }
    }

    /// 一次 watch borrow 加两次原子读，不重算 HRW：放置判定仍然只由
    /// `route()`/`admit()` 做，这里只判断上一次判定是否已经作废。
    pub(crate) fn holds(&self) -> bool {
        !self.token.is_lost()
            && self
                .placement
                .lease_held(self.lease_generation, Instant::now())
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
}
