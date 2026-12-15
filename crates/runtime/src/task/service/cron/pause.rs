use crate::task::service::control::rows::ControlFault;
use crate::task::service::TaskService;
use crate::task::storage::{ControlKind, ControlRow, TaskStoreError};
use crate::task::{CronLookupError, CronScheduleId, IntoCronScheduleId};

fn control_fault(fault: ControlFault) -> CronLookupError {
    match fault {
        ControlFault::Timeout => CronLookupError::Storage(TaskStoreError::Unavailable),
        ControlFault::Storage(error) => CronLookupError::Storage(error),
    }
}

impl TaskService {
    /// 暂停指定的 Cron 计划：在恢复前不再调度新的触发，已有执行中的实例正常完成。
    pub async fn pause_cron(&self, id: impl IntoCronScheduleId) -> Result<(), CronLookupError> {
        let id = self.ensure_active_cron(id).await?;
        let row = ControlRow::new(ControlKind::CronPause, id.to_string()).with_state(1);
        self.put_control(row, None).await.map_err(control_fault)
    }

    /// 恢复已暂停的 Cron 计划：删除暂停控制行并同步唤醒本机调度器。
    pub async fn resume_cron(&self, id: impl IntoCronScheduleId) -> Result<(), CronLookupError> {
        let id = self.ensure_active_cron(id).await?;
        self.delete_control(ControlKind::CronPause, &id.to_string())
            .await
            .map_err(control_fault)
    }

    async fn ensure_active_cron(
        &self,
        id: impl IntoCronScheduleId,
    ) -> Result<CronScheduleId, CronLookupError> {
        let id = id
            .into_cron_schedule_id()
            .map_err(CronLookupError::InvalidId)?;
        if let Some(durable) = self.inner.durable.get() {
            let read = durable.store.get_cron(id);
            tokio::time::timeout(self.inner.settings.control_timeout(), read)
                .await
                .map_err(|_| CronLookupError::Storage(TaskStoreError::Unavailable))?
                .map_err(CronLookupError::Storage)?
                .filter(|record| !record.cancelled)
                .ok_or(CronLookupError::NotFound)?;
            return Ok(id);
        }
        self.inner
            .runtime
            .cron
            .get(id)
            .filter(|record| record.is_active())
            .ok_or(CronLookupError::NotFound)?;
        Ok(id)
    }
}
