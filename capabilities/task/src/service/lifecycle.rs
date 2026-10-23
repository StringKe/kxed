use super::{ServiceInner, TaskService};
use crate::TaskControlError;
use kxed_core::plugin::PluginActivation;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const SUPERVISOR_POLL_INTERVAL: Duration = Duration::from_millis(50);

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

    /// plugin 与 direct assembly 都用它把业务准入钉在全图 Active 之后。
    /// 只接受第一次绑定，重复调用忽略，不会让后来者放宽已经生效的屏障。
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

    pub async fn drain(&self) -> Result<(), TaskControlError> {
        self.drain_for(self.inner.settings.control_timeout()).await
    }

    /// `timeout` 是 lifecycle 给这一段退出的绝对窗口，直接使用；
    /// `tasks.control_timeout` 只约束单条 `TaskService` 控制调用（无参 `drain` /
    /// `shutdown`），不再二次截断整体退出预算。
    pub async fn drain_for(&self, timeout: Duration) -> Result<(), TaskControlError> {
        let deadline = crate::runtime::deadline_after(timeout);
        self.inner.runtime.set_drain_deadline(deadline);
        let _ = crate::runtime::run_before_deadline(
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
            if self.inner.runtime.inflight.load(Ordering::Acquire) == 0 {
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
        let deadline = crate::runtime::deadline_after(timeout);
        // completion barrier 没有外层超时，这一段必须自己有界：
        // handoff 的实际耗时取决于 `CronPlacement` 实现，不能无条件等它。
        let _ = crate::runtime::run_before_deadline(
            Some(deadline),
            self.handoff_owned_schedules(deadline),
        )
        .await;
        self.close_external();
        // 先于 `stopping` 置位：退出 guard 靠它判定这次退出是被要求的，
        // 顺序反过来会让正常停止被当成 owner 故障。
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
        // abort 之后 handler future 只要一次 poll 就析构，零预算退出也必须完成这次
        // join；它与交还租约的等待一起越过调用方期限不超过一个 control_timeout。
        let control = self.inner.settings.control_timeout();
        let overrun = deadline.checked_add(control).unwrap_or(deadline);
        let join_deadline = deadline.max(crate::runtime::deadline_after(control).min(overrun));
        if tokio::time::timeout_at(join_deadline, self.inner.runtime.remote_tasks.wait())
            .await
            .is_err()
        {
            return result.and(Err(TaskControlError::Timeout));
        }
        result.and(storage)
    }

    /// janitor 持有 `RuntimeShared`，任何退出路径都要收掉它，
    /// 否则台账已经作废还会有后台任务继续按 TTL 扫描。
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
        // owner 故障退出未必留下 `JoinError`：engine 内部的 panic 可能已经在
        // worker 里被捕获，运行时销毁也只会让 join 变成普通取消。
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
