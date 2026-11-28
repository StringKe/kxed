use super::admission::timing::Timing;
use super::control::stored::{inspect, lookup_outcome, StoredControl};
use super::{TaskService, TaskServiceError};
use crate::task::durable::envelope::{unix_ms, Envelope};
use crate::task::durable::DurableRuntime;
use crate::task::idempotency::Fingerprint;
use crate::task::runtime::InflightGuard;
use crate::task::storage::{StoredTaskType, TaskAdmission, TaskStore, TaskStoreError};
use crate::task::{
    LocalCronPlacement, LocalTaskControlAdapter, TaskHandle, TaskId, TaskLookupError, TaskOptions,
    TaskOrigin, TaskSettings, TaskSpec, TaskSubmitError,
};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::marker::PhantomData;
use std::sync::Arc;

impl TaskService {
    /// host 转交存储变更提示；提示只能唤醒读取，不能替代持久状态或触发业务 handler。
    pub fn accept_storage_notification(&self, wire: &[u8]) -> Result<(), TaskSubmitError> {
        self.inner
            .durable
            .get()
            .ok_or(TaskSubmitError::Closed)?
            .signals
            .receive(wire)
    }

    pub async fn with_storage(
        settings: TaskSettings,
        state: kxed_core::plugin::AppState,
        store: Arc<dyn TaskStore>,
    ) -> Result<Self, TaskServiceError> {
        settings.validate_durable()?;
        check_health(&settings, &store).await?;
        Self::with_host(
            settings,
            crate::task::InstalledTaskAdapter::local().inner(),
            Arc::new(LocalCronPlacement),
            Arc::new(LocalTaskControlAdapter),
            state,
            Some(store),
            None,
        )
    }

    pub(super) async fn submit_stored<T: TaskSpec>(
        &self,
        durable: &DurableRuntime,
        (payload, identity): (Bytes, Bytes),
        timing: Timing,
        options: TaskOptions,
        actor: Actor,
    ) -> Result<TaskHandle<T>, TaskSubmitError> {
        let error = |error| self.fail(TaskSubmitError::Storage(error));
        let admission = self
            .stored_admission::<T>((payload, &identity), &timing, &options, actor)
            .map_err(|error| self.fail(error))?;
        if let Some(token) = options.cancellation() {
            return self
                .submit_stored_linked::<T>(durable, admission, token.clone())
                .await;
        }
        let due = admission.due_unix_ms;
        let inflight = {
            let _admission = self
                .inner
                .runtime
                .admission
                .read()
                .unwrap_or_else(|error| error.into_inner());
            self.check_external_admission()
                .map_err(|error| self.fail(error))?;
            // dispatcher 停止是永久状态，不能与可重试的 `Storage(Unavailable)` 混用。
            if durable.is_finished() {
                return Err(self.fail(TaskSubmitError::Closed));
            }
            InflightGuard::new(
                self.inner.runtime.inflight.clone(),
                self.inner.runtime.idle.clone(),
            )
        };
        let deadline = crate::task::runtime::deadline_after(self.inner.settings.admission_timeout);
        let outcome = durable.store.admit_by(admission, deadline).await;
        drop(inflight);
        let id = outcome.map_err(|failure| {
            if failure == TaskStoreError::IdempotencyConflict {
                self.fail(TaskSubmitError::IdempotencyConflict)
            } else {
                error(failure)
            }
        })?;
        durable.signals.admitted_due(T::MODE, due);
        Ok(self.stored_handle(id))
    }

    /// 持久接纳记录的唯一构造点：普通提交与事务内提交写入同一形状，幂等键与指纹因此可以互认。
    /// 指纹按 `identity`（`Prepared::identity`）算，加密声明每次密文不同也能认出同键重提。
    pub(super) fn stored_admission<T: TaskSpec>(
        &self,
        (payload, identity): (Bytes, &Bytes),
        timing: &Timing,
        options: &TaskOptions,
        actor: Actor,
    ) -> Result<TaskAdmission, TaskSubmitError> {
        let id = super::next_id();
        let origin = TaskOrigin::Instance(timing.trigger.clone());
        let fingerprint = Fingerprint::from_parts(
            T::KEY,
            T::VERSION,
            T::MODE,
            identity,
            origin.clone(),
            options,
        );
        let fingerprint =
            postcard::to_stdvec(&fingerprint).map_err(|_| TaskSubmitError::Serialization)?;
        let idempotency = options
            .idempotency_key()
            .map(|key| {
                postcard::to_stdvec(&(T::NAME, key))
                    .map(|bytes| blake3::derive_key("kxed.task.storage.key.v1", &bytes))
            })
            .transpose()
            .map_err(|_| TaskSubmitError::Serialization)?;
        let unique = options
            .unique()
            .map(|unique| {
                postcard::to_stdvec(&(T::NAME, unique.key())).map(|bytes| {
                    crate::task::storage::UniqueKey {
                        digest: blake3::derive_key("kxed.task.storage.unique.v1", &bytes),
                        policy: unique.policy(),
                        period: unique.period(),
                        replace: (unique.conflict() == crate::task::UniqueConflict::Replace)
                            .then_some(self.inner.settings.result_ttl),
                    }
                })
            })
            .transpose()
            .map_err(|_| TaskSubmitError::Serialization)?;
        let envelope = Envelope::new(T::MODE, payload, origin, timing.context_deadline, options);
        Ok(TaskAdmission {
            id,
            task_type: StoredTaskType {
                kind: T::KEY,
                name: T::NAME.to_owned(),
                version: T::VERSION,
            },
            input: envelope.encode().map_err(TaskSubmitError::Storage)?,
            due_unix_ms: unix_ms(timing.stored_due).map_err(TaskSubmitError::Storage)?,
            scheduled: timing.scheduled,
            idempotency,
            fingerprint: blake3::derive_key("kxed.task.storage.admission.v1", &fingerprint),
            actor,
            priority: options.priority().unwrap_or(T::PRIORITY),
            trace: kxed_core::trace::current(),
            exclusive: options.exclusive().cloned(),
            unique,
        })
    }

    async fn submit_stored_linked<T: TaskSpec>(
        &self,
        durable: &DurableRuntime,
        admission: TaskAdmission,
        token: crate::task::CancellationToken,
    ) -> Result<TaskHandle<T>, TaskSubmitError> {
        let id = admission.id;
        let deadline = crate::task::runtime::deadline_after(self.inner.settings.admission_timeout);
        let reservation = durable
            .linked
            .reserve(admission.input.len(), &token, deadline)
            .await
            .map_err(|error| self.fail(error))?;
        let reply = {
            let _admission = self
                .inner
                .runtime
                .admission
                .read()
                .unwrap_or_else(|error| error.into_inner());
            self.check_external_admission()
                .map_err(|error| self.fail(error))?;
            if durable.is_finished() {
                return Err(self.fail(TaskSubmitError::Closed));
            }
            let inflight = InflightGuard::new(
                self.inner.runtime.inflight.clone(),
                self.inner.runtime.idle.clone(),
            );
            durable
                .linked
                .admit(admission, T::MODE, token, deadline, reservation, inflight)
                .map_err(|error| self.fail(error))?
        };
        // 接纳和取消监听已交给 runtime，调用方丢弃 future 不能拆掉已提交任务的关联。
        let id = reply
            .await
            .unwrap_or(Err(TaskSubmitError::Storage(
                TaskStoreError::CommitUnknown(id),
            )))
            .map_err(|error| self.fail(error))?;
        Ok(self.stored_handle(id))
    }

    pub(super) async fn lookup_stored<T: TaskSpec>(
        &self,
        durable: &DurableRuntime,
        id: TaskId,
    ) -> Result<TaskHandle<T>, TaskLookupError> {
        let found = inspect::<T>(&*durable.store, id, self.inner.settings.control_timeout()).await;
        if let Some(outcome) = lookup_outcome(&found) {
            self.inner.runtime.metrics.record_lookup(outcome);
        }
        found?;
        Ok(self.stored_handle(id))
    }

    pub(super) fn stored_handle<T: TaskSpec>(&self, id: TaskId) -> TaskHandle<T> {
        TaskHandle::new(
            id,
            Arc::new(StoredControl::<T> {
                owner: self.inner.clone(),
                id,
                marker: PhantomData,
                decoded: tokio::sync::OnceCell::new(),
            }),
        )
    }
}

pub(crate) async fn check_health(
    settings: &TaskSettings,
    store: &Arc<dyn TaskStore>,
) -> Result<(), TaskServiceError> {
    tokio::time::timeout(settings.storage_startup_timeout, store.health())
        .await
        .map_err(|_| TaskServiceError::Storage(TaskStoreError::Unavailable))?
        .map_err(TaskServiceError::Storage)
}
