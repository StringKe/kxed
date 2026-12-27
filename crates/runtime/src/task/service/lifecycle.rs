use super::{ServiceInner, TaskService};
use crate::task::TaskControlError;
use kxed_core::plugin::PluginActivation;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const SUPERVISOR_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// 任务预排空状态快照，供管理端口 `GET/POST/DELETE /drain/tasks` 与 `POST /drain/tasks/resume` 返回。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskDrainStatus {
    pub draining: bool,
    pub in_flight: usize,
}

impl TaskDrainStatus {
    pub const fn idle() -> Self {
        Self {
            draining: false,
            in_flight: 0,
        }
    }
}

/// 用例的进度见证：supervisor 去取 scheduler 锁、开始等 plugin stop 的次数。
#[cfg(test)]
#[derive(Default)]
pub(crate) struct SupervisorProbe {
    pub locking: std::sync::atomic::AtomicUsize,
    pub awaiting_stop: std::sync::atomic::AtomicUsize,
}

impl TaskService {
    pub(crate) async fn supervise(
        self,
        stop: kxed_core::plugin::PluginStopToken,
        draining: tokio_util::sync::CancellationToken,
    ) -> kxed_core::plugin::PluginResult {
        loop {
            // 先登记 waiter 再读状态，scheduler 退出后紧接着的 Plugin stop 不能抢在检测之前。
            let done = self.inner.runtime.done_notify.notified();
            tokio::pin!(done);
            done.as_mut().enable();
            let finished = self.inner.runtime.done.load(Ordering::Acquire) || {
                #[cfg(test)]
                self.inner
                    .runtime
                    .supervisor_probe
                    .locking
                    .fetch_add(1, Ordering::AcqRel);
                self.inner
                    .scheduler
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .as_ref()
                    .is_none_or(JoinHandle::is_finished)
            };
            let durable = self
                .inner
                .durable
                .get()
                .filter(|durable| durable.is_finished());
            // 授权在观察之后判定：begin_drain 先于任何授权停止，读到退出时授权必然已可见。
            if stop.is_cancelled() {
                return Ok(());
            }
            if draining.is_cancelled() {
                // completion barrier 可先停止 Task，只有 Plugin drain 能授权 supervisor 退出。
                #[cfg(test)]
                self.inner
                    .runtime
                    .supervisor_probe
                    .awaiting_stop
                    .fetch_add(1, Ordering::AcqRel);
                stop.cancelled().await;
                return Ok(());
            }
            if finished || durable.is_some() {
                self.close_external();
                // shutdown 会先停止 dispatcher，不能把主动停止误报成存储故障。
                let shutdown_requested = self
                    .inner
                    .runtime
                    .shutdown_requested
                    .load(Ordering::Acquire);
                let message = match durable {
                    Some(durable) if !finished && !shutdown_requested => {
                        format!("Task storage dispatcher {}", durable.failure().await)
                    }
                    _ => "Task scheduler stopped before plugin drain".to_owned(),
                };
                return Err(message.into());
            }
            // 首次 poll 必须先检查 owner，已经停止的 scheduler 不能越过启动屏障。
            tokio::select! {
                biased;
                () = &mut done => {}
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(SUPERVISOR_POLL_INTERVAL) => {}
            }
        }
    }

    /// 将业务准入绑定至插件图激活屏障；仅首次绑定生效。
    pub fn bind_activation(&self, activation: PluginActivation) {
        let _ = self.inner.runtime.activation.set(activation);
    }

    pub fn close_external(&self) {
        let _admission = self
            .inner
            .runtime
            .admission
            .write()
            .unwrap_or_else(|error| error.into_inner());
        self.inner
            .runtime
            .external_open
            .store(false, Ordering::Release);
        self.inner.runtime.cron.close();
    }

    /// 启动两阶段任务预排空：停止本实例继续领取新任务与新 Cron 触发，并触发 `drain_token` 通知运行中的长任务主动交还。
    pub fn begin_task_drain(&self) -> TaskDrainStatus {
        self.inner.runtime.begin_task_drain();
        self.task_drain_status()
    }

    /// 进入不可逆停机排空态（SIGTERM 摘流或停机启动时调用）：停止新领取、取消 `drain_token`、记录排空起点并拒绝后续恢复。
    pub fn begin_shutdown_drain(&self) -> TaskDrainStatus {
        self.inner.runtime.begin_shutdown_drain();
        self.task_drain_status()
    }

    /// 返回自进入不可逆停机排空以来已经过的时间，供 `MailboxPlugin` barrier 与 `TaskPlugin::drain` 共用同一份排空预算。
    pub fn shutdown_drain_elapsed(&self) -> Duration {
        self.inner.runtime.shutdown_drain_elapsed()
    }

    /// 抵扣自停机摘流起已经过的排空时间，返回当前仍剩余的任务排空上限。
    pub fn remaining_drain_cap(&self, cap: Duration) -> Duration {
        cap.saturating_sub(self.shutdown_drain_elapsed())
    }

    /// 解除任务预排空：恢复本实例领取新任务与新 Cron 触发。
    /// 返回 `(resumed, status)`；若实例已进入不可逆的停机阶段，返回 `(false, status)` 且 `draining` 保持为 `true`。
    pub fn resume_task_drain(&self) -> (bool, TaskDrainStatus) {
        let resumed = self.inner.runtime.resume_task_drain();
        if resumed && let Some(durable) = self.inner.durable.get() {
            durable.signals.admitted[0].notify_one();
            durable.signals.admitted[1].notify_one();
        }
        (resumed, self.task_drain_status())
    }

    /// 本实例是否已进入任务预排空或停机排空状态。
    pub fn is_task_draining(&self) -> bool {
        self.inner.runtime.is_task_draining()
    }

    /// 返回当前仍在途的任务计数（含本地执行、持久领取与入站远端执行），归零表示可安全进入停机。
    pub fn in_flight_tasks(&self) -> usize {
        self.inner.runtime.inflight.count()
    }

    /// 返回当前任务预排空状态快照。
    pub fn task_drain_status(&self) -> TaskDrainStatus {
        TaskDrainStatus {
            draining: self.is_task_draining(),
            in_flight: self.in_flight_tasks(),
        }
    }

    pub async fn drain(&self) -> Result<(), TaskControlError> {
        self.drain_for(self.inner.settings.control_timeout()).await
    }

    /// 在给定的 `timeout` 窗口内交接活跃 Cron 计划、关闭外部准入并等待在途工作排空。
    pub async fn drain_for(&self, timeout: Duration) -> Result<(), TaskControlError> {
        let deadline = crate::task::runtime::deadline_after(timeout);
        self.inner.runtime.set_drain_deadline(deadline);
        self.inner.runtime.begin_shutdown_drain();
        let _ = crate::task::runtime::run_before_deadline(
            Some(deadline),
            self.handoff_owned_schedules(deadline),
        )
        .await;
        self.close_external();
        self.inner.runtime.draining.store(true, Ordering::Release);
        self.inner.runtime.drain_started.cancel();
        self.inner.runtime.notify.notify_one();
        loop {
            let idle = self.inner.runtime.idle.notified();
            tokio::pin!(idle);
            // `notify_waiters` 只唤醒已经入队的 waiter，enable 之后才算入队。
            idle.as_mut().enable();
            if self.inner.runtime.inflight.count() == 0 {
                return Ok(());
            }
            if tokio::time::timeout_at(deadline, idle).await.is_err() {
                self.inner.runtime.log_drain_timeout();
                return Err(TaskControlError::Timeout);
            }
        }
    }

    pub async fn shutdown(&self) -> Result<(), TaskControlError> {
        self.shutdown_for(self.inner.settings.control_timeout())
            .await
    }

    pub async fn shutdown_for(&self, timeout: Duration) -> Result<(), TaskControlError> {
        let deadline = crate::task::runtime::deadline_after(timeout);
        self.inner.runtime.begin_shutdown_drain();
        // completion barrier 无外层超时，此处显式约束 handoff 的最长等待时间。
        let _ = crate::task::runtime::run_before_deadline(
            Some(deadline),
            self.handoff_owned_schedules(deadline),
        )
        .await;
        self.close_external();
        // 先置 `shutdown_requested` 再置 `stopping`，以便退出守卫识别主动停机而非异常故障。
        self.inner
            .runtime
            .shutdown_requested
            .store(true, Ordering::Release);
        self.inner.runtime.stopping.store(true, Ordering::Release);
        self.inner.runtime.drain_started.cancel();
        self.inner.runtime.lease_stop.cancel();
        self.inner.runtime.remote_tasks.abort_and_close();
        self.inner.runtime.notify.notify_one();
        let storage = match self.inner.durable.get() {
            Some(durable) => durable.shutdown_by(deadline).await,
            None => Ok(()),
        };
        let result = self.wait_scheduler(deadline).await;
        if result.is_err() {
            self.inner.abort_scheduler().await;
            self.inner.runtime.force_cleanup();
        }
        self.stop_janitor(deadline).await;
        // abort 后仍需一次轮询析构处理器 future，与租约交还等待合计超出调用方期限至多一个 `control_timeout`。
        let control = self.inner.settings.control_timeout();
        let overrun = deadline.checked_add(control).unwrap_or(deadline);
        let join_deadline =
            deadline.max(crate::task::runtime::deadline_after(control).min(overrun));
        if tokio::time::timeout_at(join_deadline, self.inner.runtime.remote_tasks.wait())
            .await
            .is_err()
        {
            return result.and(Err(TaskControlError::Timeout));
        }
        result.and(storage)
    }

    /// 停止持有 `RuntimeShared` 的 janitor 后台任务，防止台账作废后继续按 TTL 扫描。
    async fn stop_janitor(&self, deadline: Instant) {
        let Some(mut handle) = self.inner.runtime.janitor.request_stop() else {
            return;
        };
        if tokio::time::timeout_at(deadline, &mut handle)
            .await
            .is_err()
        {
            handle.abort();
            let _ = handle.await;
        }
    }

    async fn wait_scheduler(&self, deadline: Instant) -> Result<(), TaskControlError> {
        loop {
            let done = self.inner.runtime.done_notify.notified();
            tokio::pin!(done);
            done.as_mut().enable();
            if self.inner.runtime.done.load(Ordering::Acquire) {
                break;
            }
            tokio::time::timeout_at(deadline, done)
                .await
                .map_err(|_| TaskControlError::Timeout)?;
        }
        // engine 内部捕获的 panic 或运行时销毁未必产生 `JoinError`，需额外检查 `owner_failed` 标志。
        if self.inner.runtime.owner_failed.load(Ordering::Acquire) {
            self.inner.abort_scheduler().await;
            return Err(TaskControlError::OwnerUnavailable);
        }
        if let Some(mut handle) = self.inner.take_scheduler() {
            match tokio::time::timeout_at(deadline, &mut handle).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => return Err(TaskControlError::OwnerUnavailable),
                Err(_) => {
                    handle.abort();
                    let _ = handle.await;
                    return Err(TaskControlError::Timeout);
                }
            }
        }
        Ok(())
    }
}

impl ServiceInner {
    fn take_scheduler(&self) -> Option<JoinHandle<()>> {
        self.scheduler
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    async fn abort_scheduler(&self) {
        if let Some(handle) = self.take_scheduler() {
            handle.abort();
            let _ = handle.await;
        }
    }
}

impl Drop for ServiceInner {
    fn drop(&mut self) {
        self.runtime.external_open.store(false, Ordering::Release);
        self.runtime
            .shutdown_requested
            .store(true, Ordering::Release);
        self.runtime.stopping.store(true, Ordering::Release);
        self.runtime.lease_stop.cancel();
        self.runtime.janitor.abort();
        self.runtime.remote_tasks.abort_and_close();
        self.runtime.force_cleanup();
        if let Some(handle) = self
            .scheduler
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            handle.abort();
        }
    }
}
