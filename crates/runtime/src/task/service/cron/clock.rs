use crate::task::service::TaskService;
use crate::task::{CronLookupError, CronTriggerError};

impl TaskService {
    /// 把 Cron 的到期判断对到应用时间：`offset_ms` 是应用时间减存储时间，`TestApp::sync_cron_clock` 按 `TestClock` 算出。
    /// 返回时前移范围内的 occurrence 已按各计划的 misfire 与 overlap 策略落定；租约、延迟 Task 与保留期仍按存储时钟。
    /// 内存模式的计划以 tokio 定时器驱动、无法跟随，有计划时返回 [`CronTriggerError::ProcessLocal`]。
    pub async fn follow_cron_clock(&self, offset_ms: i64) -> Result<(), CronTriggerError> {
        let Some(durable) = self.inner.durable.get() else {
            return match self.inner.runtime.cron.active_schedules() {
                0 => Ok(()),
                _ => Err(CronTriggerError::ProcessLocal),
            };
        };
        durable
            .follow_cron_clock(offset_ms, &self.inner.runtime, &self.inner.registry)
            .await
            .map_err(|error| CronTriggerError::Lookup(CronLookupError::Storage(error)))
    }
}
