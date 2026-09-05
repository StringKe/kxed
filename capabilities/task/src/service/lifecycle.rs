use super::{ServiceInner, TaskService};
use crate::TaskControlError;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const SUPERVISOR_POLL_INTERVAL: Duration = Duration::from_millis(50);

impl TaskService {
    pub(crate) async fn supervise(
        self,
        stop: kxed_core::plugin::PluginStopToken,
    ) -> kxed_core::plugin::PluginResult {
        loop {
            if stop.is_cancelled() {
                return Ok(());
            }
            let finished = self
                .inner
                .scheduler
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_ref()
                .is_none_or(JoinHandle::is_finished);
            if finished {
                self.close_external();
                return Err("Task scheduler stopped before plugin drain".into());
            }
            // 首次 poll 必须先检查 owner，已经停止的 scheduler 不能越过启动屏障。
            tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(SUPERVISOR_POLL_INTERVAL) => {}
            }
        }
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
        self.drain_for(self.inner.settings.control_deadline).await
    }

    /// `timeout` 是 lifecycle 给这一段退出的绝对窗口，直接使用；
    /// `control_deadline` 只约束单条 `TaskService` 控制调用（无参 `drain` /
    /// `shutdown`），不再二次截断整体退出预算。
    pub async fn drain_for(&self, timeout: Duration) -> Result<(), TaskControlError> {
        let deadline = crate::runtime::deadline_after(timeout);
        self.inner.runtime.set_drain_deadline(deadline);
        self.handoff_owned_schedules(deadline).await;
        self.close_external();
        self.inner.runtime.draining.store(true, Ordering::Release);
        self.inner.runtime.notify.notify_one();
        loop {
            let idle = self.inner.runtime.idle.notified();
            if self.inner.runtime.inflight.load(Ordering::Acquire) == 0 {
                return Ok(());
            }
            tokio::time::timeout_at(deadline, idle)
                .await
                .map_err(|_| TaskControlError::Timeout)?;
        }
    }

    pub async fn shutdown(&self) -> Result<(), TaskControlError> {
        self.shutdown_for(self.inner.settings.control_deadline)
            .await
    }

    pub async fn shutdown_for(&self, timeout: Duration) -> Result<(), TaskControlError> {
        let deadline = crate::runtime::deadline_after(timeout);
        self.handoff_owned_schedules(deadline).await;
        self.close_external();
        self.inner.runtime.stopping.store(true, Ordering::Release);
        self.inner.runtime.remote_tasks.abort_and_close();
        self.inner.runtime.notify.notify_one();
        let result = self.wait_scheduler(deadline).await;
        if result.is_err() {
            self.inner.abort_scheduler().await;
            self.inner.runtime.force_cleanup();
        }
        self.inner.runtime.remote_tasks.wait().await;
        result
    }

    async fn wait_scheduler(&self, deadline: Instant) -> Result<(), TaskControlError> {
        loop {
            let done = self.inner.runtime.done_notify.notified();
            if self.inner.runtime.done.load(Ordering::Acquire) {
                break;
            }
            tokio::time::timeout_at(deadline, done)
                .await
                .map_err(|_| TaskControlError::Timeout)?;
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
        self.runtime.stopping.store(true, Ordering::Release);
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
