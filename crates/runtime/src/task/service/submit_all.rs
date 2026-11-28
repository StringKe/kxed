use super::admission::Prepared;
use super::TaskService;
use crate::task::runtime::InflightGuard;
use crate::task::storage::{Exclusive, TaskStoreError};
use crate::task::{
    IdempotencyKey, InstanceTrigger, TaskHandle, TaskOptions, TaskSpec, TaskSubmitError,
};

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
        self.admit_batch(tasks.into_iter().map(|task| (task, None)))
            .await
    }

    /// 与 [`TaskService::submit_all`] 相同，每条另带自己的幂等键，同键重提收敛到第一次接纳的记录；框架内部用于 durable Event 的各订阅者记录。
    /// 存储不支持整批接纳时返回 `Storage(UnsupportedBackend)`，没有写入任何一条。
    #[doc(hidden)]
    pub async fn submit_keyed<T: TaskSpec>(
        &self,
        tasks: impl IntoIterator<Item = (T, IdempotencyKey)>,
    ) -> Result<Vec<TaskHandle<T>>, TaskSubmitError> {
        self.admit_batch(tasks.into_iter().map(|(task, key)| (task, Some(key))))
            .await
    }

    async fn admit_batch<T: TaskSpec>(
        &self,
        tasks: impl Iterator<Item = (T, Option<IdempotencyKey>)>,
    ) -> Result<Vec<TaskHandle<T>>, TaskSubmitError> {
        // 只取到上限加一条：超过上限时不必把调用方的整个迭代器读进内存。
        let tasks: Vec<(T, Option<IdempotencyKey>)> = tasks.take(MAX_SUBMIT_ALL + 1).collect();
        if tasks.len() > MAX_SUBMIT_ALL {
            return Err(self.fail(TaskSubmitError::TooLarge));
        }
        let Some(durable) = self.inner.durable.get() else {
            let mut handles = Vec::with_capacity(tasks.len());
            for (task, key) in tasks {
                let options = declared(&task, key).map_err(|error| self.fail(error))?;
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
        for (task, key) in &tasks {
            let options = declared(task, key.clone()).map_err(reject)?;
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
            let admission =
                self.stored_admission::<T>((payload, &identity), &timing, &options, actor.clone());
            admissions.push(admission.map_err(reject)?);
        }
        let due = admissions
            .iter()
            .map(|admission| admission.due_unix_ms)
            .min();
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
        let deadline = crate::task::runtime::deadline_after(self.inner.settings.admission_timeout);
        let outcome = durable.store.admit_all(admissions, deadline).await;
        drop(inflight);
        let ids = outcome.map_err(|failure| match failure {
            // 存储没有整批接纳的能力，一条也没写，不是拒绝；调用方可以退回逐条接纳。
            TaskStoreError::UnsupportedBackend => {
                TaskSubmitError::Storage(TaskStoreError::UnsupportedBackend)
            }
            TaskStoreError::IdempotencyConflict => reject(TaskSubmitError::IdempotencyConflict),
            failure => reject(TaskSubmitError::Storage(failure)),
        })?;
        if let Some(due) = due {
            durable.signals.admitted_due(T::MODE, due);
        }
        #[cfg(feature = "testing")]
        for submission in &recorded {
            crate::task::testing::submitted(submission);
        }
        Ok(ids.into_iter().map(|id| self.stored_handle(id)).collect())
    }
}

/// 与 `ctx.submit(task)` 加上 `.key(..)` 时相同的选项：键取实例上的声明模板，处置取声明。
fn declared<T: TaskSpec>(
    task: &T,
    key: Option<IdempotencyKey>,
) -> Result<TaskOptions, TaskSubmitError> {
    let exclusive = task
        .exclusive_key()
        .map(|key| Exclusive::new(key, T::EXCLUSIVE_POLICY))
        .transpose()?;
    let unique = crate::task::submit::UniqueTerms::declared(task).build()?;
    let options = TaskOptions::default()
        .with_exclusive(exclusive)
        .with_unique(unique);
    Ok(match key {
        Some(key) => options.with_idempotency_key(key),
        None => options,
    })
}
