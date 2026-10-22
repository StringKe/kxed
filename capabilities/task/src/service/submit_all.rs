use super::admission::Prepared;
use super::TaskService;
use crate::runtime::InflightGuard;
use crate::storage::{Exclusive, TaskStoreError, Unique};
use crate::{InstanceTrigger, TaskHandle, TaskOptions, TaskSpec, TaskSubmitError};

/// `submit_all` 单次至多接纳的条数；一个事务或一次脚本的大小与耗时据此有界。
const MAX_SUBMIT_ALL: usize = 1_000;

impl TaskService {
    /// 一次立即接纳同一类型的一批 Task，返回同序的 handle，选项取声明缺省值；至多 1000 条，超过返回 [`TaskSubmitError::TooLarge`]。
    /// SQL 存储一个事务、Redis 存储一次脚本，全成或全不成；结论未知时返回 `Storage(CommitUnknown(id))`，`id` 是第一条不带唯一键的记录，读它即知整批是否写入。
    /// 显式内存模式逐条接纳，中途失败时已接纳的不撤回，不保证原子。
    pub async fn submit_all<T: TaskSpec>(
        &self,
        tasks: impl IntoIterator<Item = T>,
    ) -> Result<Vec<TaskHandle<T>>, TaskSubmitError> {
        // 只取到上限加一条：超过上限时不必把调用方的整个迭代器读进内存。
        let tasks: Vec<T> = tasks.into_iter().take(MAX_SUBMIT_ALL + 1).collect();
        if tasks.len() > MAX_SUBMIT_ALL {
            return Err(self.fail(TaskSubmitError::TooLarge));
        }
        let Some(durable) = self.inner.durable.get() else {
            let mut handles = Vec::with_capacity(tasks.len());
            for task in tasks {
                let options = declared(&task).map_err(|error| self.fail(error))?;
                handles.push(self.admit(task, InstanceTrigger::Now, options).await?);
            }
            return Ok(handles);
        };
        if tasks.is_empty() {
            return Ok(Vec::new());
        }
        // 整批拒绝时每一条都没有接纳，拒绝指标按条计。
        let count = tasks.len();
        let reject = |error: TaskSubmitError| {
            for _ in 1..count {
                self.inner.runtime.metrics.record_reject(&error);
            }
            self.fail(error)
        };
        let actor = kxed_core::audit::current_actor();
        let mut admissions = Vec::with_capacity(count);
        #[cfg(feature = "testing")]
        let mut recorded = Vec::with_capacity(count);
        for task in &tasks {
            let options = declared(task).map_err(reject)?;
            let Prepared {
                options,
                timing,
                payload,
                identity,
                plain,
                ..
            } = self
                .prepare(task, InstanceTrigger::Now, options)
                .map_err(reject)?;
            #[cfg(feature = "testing")]
            recorded.push(timing.recorded(T::NAME, &plain, &options));
            let _ = plain;
            let admission = self.stored_admission::<T>(
                (payload, &identity),
                &timing,
                &options,
                actor.clone(),
            );
            admissions.push(admission.map_err(reject)?);
        }
        let due = admissions.iter().map(|admission| admission.due_unix_ms).min();
        let inflight = {
            let _admission = self
                .inner
                .runtime
                .admission
                .read()
                .unwrap_or_else(|error| error.into_inner());
            self.check_external_admission().map_err(reject)?;
            if durable.is_finished() {
                return Err(reject(TaskSubmitError::Closed));
            }
            InflightGuard::new(
                self.inner.runtime.inflight.clone(),
                self.inner.runtime.idle.clone(),
            )
        };
        let deadline = crate::runtime::deadline_after(self.inner.settings.admission_timeout);
        let outcome = durable.store.admit_all(admissions, deadline).await;
        drop(inflight);
        let ids = outcome.map_err(|failure| {
            reject(match failure {
                TaskStoreError::IdempotencyConflict => TaskSubmitError::IdempotencyConflict,
                failure => TaskSubmitError::Storage(failure),
            })
        })?;
        if let Some(due) = due {
            durable.signals.admitted_due(T::MODE, due);
        }
        #[cfg(feature = "testing")]
        for submission in &recorded {
            crate::testing::submitted(submission);
        }
        Ok(ids.into_iter().map(|id| self.stored_handle(id)).collect())
    }
}

/// 与 `ctx.submit(task)` 不加链式设置时相同的选项：键取实例上的声明模板，处置取声明。
fn declared<T: TaskSpec>(task: &T) -> Result<TaskOptions, TaskSubmitError> {
    let exclusive = task
        .exclusive_key()
        .map(|key| Exclusive::new(key, T::EXCLUSIVE_POLICY))
        .transpose()?;
    let unique = task
        .unique_key()
        .map(|key| Unique::new(key, T::UNIQUE_POLICY))
        .transpose()?;
    Ok(TaskOptions::default()
        .with_exclusive(exclusive)
        .with_unique(unique))
}
