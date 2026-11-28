use super::control::cancel_local;
use super::control::stored::{cancel_snapshot, control_error, inspect_snapshot, lookup_outcome};
use super::dead::describe;
use super::TaskService;
use crate::task::entry::ResultSnapshot;
use crate::task::{
    CancelOutcome, DeadLetterFailure, IntoTaskId, TaskControlError, TaskId, TaskLookupError,
    TaskStatus,
};

/// [`TaskService::inspect_any`] 的结论：不需要 Task 类型就能读到的字段。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TaskInfo {
    pub id: TaskId,
    pub name: String,
    pub version: u32,
    pub status: TaskStatus,
    /// 失败终态的 code 与文本；未结束、成功、取消、超期，或结果已回收、读不出来时为 `None`。
    pub failure: Option<DeadLetterFailure>,
}

impl TaskService {
    /// 只凭 id 读一条 Task，供运维命令这类拿不到 Task 类型的调用方使用；业务代码用 `lookup_task` 取类型化 handle。
    /// 持久模式读共享存储，内存模式只看本进程持有的记录。id 文本不合法返回 `InvalidId`（400）。
    pub async fn inspect_any(&self, id: impl IntoTaskId) -> Result<TaskInfo, TaskLookupError> {
        let id = id.into_task_id().map_err(TaskLookupError::InvalidId)?;
        let registry = &self.inner.registry;
        let Some(durable) = self.inner.durable.get() else {
            let entry = self
                .inner
                .runtime
                .get(id)
                .ok_or(TaskLookupError::NotFound)?;
            let failure = match entry.result_snapshot() {
                ResultSnapshot::Stored { wire, .. } => describe(registry, &wire),
                ResultSnapshot::Pending | ResultSnapshot::Expired => None,
            };
            return Ok(TaskInfo {
                id,
                name: entry.name.to_owned(),
                version: entry.version,
                status: entry.status(),
                failure,
            });
        };
        let deadline = self.inner.settings.control_timeout();
        let found = inspect_snapshot(&*durable.store, id, deadline).await;
        if let Some(outcome) = lookup_outcome(&found) {
            self.inner.runtime.metrics.record_lookup(outcome);
        }
        let snapshot = found?;
        let failure = snapshot
            .result
            .as_deref()
            .and_then(|wire| describe(registry, wire));
        Ok(TaskInfo {
            id,
            name: snapshot.task_type.name,
            version: snapshot.task_type.version,
            status: snapshot.status,
            failure,
        })
    }

    /// 只凭 id 取消一条 Task，语义与 `TaskHandle::cancel` 相同：已在终态返回 `TooLate`，结论计入取消指标。
    /// 持久模式写共享存储，内存模式只取消本进程持有的记录。
    pub async fn cancel_any(&self, id: impl IntoTaskId) -> Result<CancelOutcome, TaskControlError> {
        let id = id.into_task_id().map_err(TaskControlError::InvalidId)?;
        let Some(durable) = self.inner.durable.get() else {
            let entry = self
                .inner
                .runtime
                .get(id)
                .ok_or(TaskControlError::NotFound)?;
            return cancel_local(&self.inner, &entry).await;
        };
        let deadline = self.inner.settings.control_timeout();
        let snapshot = inspect_snapshot(&*durable.store, id, deadline)
            .await
            .map_err(control_error)?;
        let outcome = cancel_snapshot(&self.inner, id, snapshot).await?;
        let too_late = matches!(outcome, CancelOutcome::TooLate { .. });
        self.inner.runtime.metrics.record_cancel(too_late);
        Ok(outcome)
    }

    /// 内存模式下 Task、死信与 Cron 计划只在本进程内存里，命令进程看不到服务进程的记录。
    pub(crate) fn process_local(&self) -> bool {
        self.inner.durable.get().is_none()
    }

    /// 内存 SQLite 打开了也是每个进程各一份，命令进程同样看不到服务进程的记录。
    pub(crate) fn in_memory_sqlite(&self) -> bool {
        self.inner.store_scope.get().is_some_and(|scope| {
            scope.locality() == crate::task::storage::TaskStoreLocality::SqliteInMemory
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::task::{
        CancelOutcome, CronLookupError, CronScheduleId, CronTriggerError, NormalTask,
        ParseCronScheduleIdError, ParseTaskIdError, TaskCtx, TaskLookupError, TaskMode,
        TaskService, TaskSettings, TaskSpec, TaskStatus,
    };
    use kxed_core::testing::UNTESTED_LEASE;

    #[derive(Clone, serde::Serialize, serde::Deserialize)]
    struct Parked;

    impl TaskSpec for Parked {
        type Output = ();
        type Error = String;
        const KEY: u64 = 44_471;
        const NAME: &'static str = "test.inspect.parked";
        const VERSION: u32 = 1;
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 128;
    }

    impl NormalTask for Parked {
        async fn run(self, _context: &TaskCtx) -> Result<(), String> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn in_memory_tasks_are_read_and_cancelled_by_id_and_cron_triggers_stay_process_local() {
        let service = TaskService::new(TaskSettings::default()).unwrap();
        service.register_normal::<Parked>().unwrap();
        let handle = service.submit(Parked).after(UNTESTED_LEASE).await.unwrap();
        let info = service.inspect_any(handle.id()).await.unwrap();
        assert_eq!((info.name.as_str(), info.version), (Parked::NAME, 1));
        assert!(!info.status.is_terminal() && info.failure.is_none());
        let text = handle.id().to_string();
        assert_eq!(
            service.cancel_any(&text).await.unwrap(),
            CancelOutcome::Cancelled
        );
        let cancelled = service.inspect_any(&text).await.unwrap();
        assert_eq!(cancelled.status, TaskStatus::Cancelled);
        assert_eq!(
            service.cancel_any(handle.id()).await.unwrap(),
            CancelOutcome::Cancelled,
            "cancelling twice is idempotent"
        );
        assert_eq!(
            service.inspect_any("not-a-task-id").await.unwrap_err(),
            TaskLookupError::InvalidId(ParseTaskIdError)
        );
        let schedule = CronScheduleId::from_bytes([9; 16]);
        assert_eq!(
            service.trigger_cron(schedule).await,
            Err(CronTriggerError::ProcessLocal)
        );
        assert!(service.dead_census().await.unwrap().is_empty());
        assert!(service.process_local());
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn lookup_and_cron_controls_take_the_id_or_its_text() {
        let service = TaskService::new(TaskSettings::default()).unwrap();
        service.register_normal::<Parked>().unwrap();
        let handle = service.submit(Parked).after(UNTESTED_LEASE).await.unwrap();
        let text = handle.id().to_string();
        let by_id = service.lookup_task::<Parked>(handle.id()).await.unwrap();
        let by_text = service.lookup_task::<Parked>(&text).await.unwrap();
        assert_eq!((by_id.id(), by_text.id()), (handle.id(), handle.id()));
        assert_eq!(
            service.lookup_task::<Parked>("not-a-task-id").await.err(),
            Some(TaskLookupError::InvalidId(ParseTaskIdError))
        );
        let invalid = CronLookupError::InvalidId(ParseCronScheduleIdError);
        assert_eq!(
            service.lookup_cron::<Parked>("not-a-schedule").await.err(),
            Some(invalid)
        );
        let unknown = CronScheduleId::from_bytes([9; 16]).to_string();
        assert_eq!(
            service.lookup_cron::<Parked>(&unknown).await.err(),
            Some(CronLookupError::NotFound)
        );
        assert_eq!(
            service.trigger_cron("not-a-schedule").await,
            Err(CronTriggerError::Lookup(invalid))
        );
        assert_eq!(
            service.trigger_cron(&unknown).await,
            Err(CronTriggerError::ProcessLocal)
        );
        handle.cancel().await.unwrap();
        service.shutdown().await.unwrap();
    }
}
