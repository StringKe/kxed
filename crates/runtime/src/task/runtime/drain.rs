use super::RuntimeShared;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::Instant;

/// 任务预排空与不可逆停机排空状态，由同一把写锁串行化防止并发恢复重新开门。
pub(super) struct TaskDrainState {
    token: crate::task::CancellationToken,
    shutdown_locked: bool,
    shutdown_since: Option<Instant>,
}

impl TaskDrainState {
    pub(super) fn new() -> Self {
        Self {
            token: crate::task::CancellationToken::new(),
            shutdown_locked: false,
            shutdown_since: None,
        }
    }
}

impl RuntimeShared {
    /// 读取当前生效的任务预排空令牌；新启动的任务拿到解除预排空后的新令牌。
    pub(crate) fn current_drain_token(&self) -> crate::task::CancellationToken {
        self.drain_state
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .token
            .clone()
    }

    /// 触发任务预排空：停止本实例继续领取新任务与新 Cron 触发，并唤醒运行中任务的 `drain_token`。
    pub(crate) fn begin_task_drain(&self) {
        self.drain_state
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .token
            .cancel();
        self.notify.notify_one();
    }

    /// 进入不可逆停机排空态：同一写锁下置位锁定标记、记录排空起点并取消令牌，杜绝并发恢复重新开门。
    pub(crate) fn begin_shutdown_drain(&self) {
        let mut state = self
            .drain_state
            .write()
            .unwrap_or_else(|error| error.into_inner());
        state.shutdown_locked = true;
        state.shutdown_since.get_or_insert_with(Instant::now);
        state.token.cancel();
        drop(state);
        self.notify.notify_one();
    }

    pub(crate) fn shutdown_drain_elapsed(&self) -> Duration {
        self.drain_state
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .shutdown_since
            .map_or(Duration::ZERO, |since| since.elapsed())
    }

    pub(crate) fn is_shutdown_draining(&self) -> bool {
        self.drain_state
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .shutdown_locked
    }

    /// 解除通过管理端口发起的任务预排空，恢复领取新任务与 Cron 触发。
    /// 若实例已进入不可逆的停机阶段，拒绝恢复并返回 `false`。
    pub(crate) fn resume_task_drain(&self) -> bool {
        let mut state = self
            .drain_state
            .write()
            .unwrap_or_else(|error| error.into_inner());
        if state.shutdown_locked
            || self.draining.load(Ordering::Acquire)
            || self.stopping.load(Ordering::Acquire)
            || self.shutdown_requested.load(Ordering::Acquire)
        {
            return false;
        }
        if state.token.is_cancelled() {
            state.token = crate::task::CancellationToken::new();
        }
        drop(state);
        self.notify.notify_one();
        true
    }

    pub(crate) fn is_task_draining(&self) -> bool {
        if self.draining.load(Ordering::Acquire) {
            return true;
        }
        let state = self
            .drain_state
            .read()
            .unwrap_or_else(|error| error.into_inner());
        state.shutdown_locked || state.token.is_cancelled()
    }
}
