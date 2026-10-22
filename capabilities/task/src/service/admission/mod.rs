pub(super) mod timing;

use super::TaskService;
use crate::codec::{encode_payload, PayloadError};
use crate::registry::ErasedRunner;
use crate::runtime::{admit_encoded_root, EncodedRoot};
use crate::{InstanceTrigger, TaskHandle, TaskOptions, TaskOrigin, TaskSpec, TaskSubmitError};
use bytes::Bytes;
use std::any::TypeId;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use timing::Timing;

pub(super) struct Prepared {
    pub options: TaskOptions,
    pub runner: Arc<dyn ErasedRunner>,
    pub timing: Timing,
    pub payload: Bytes,
    /// 幂等指纹按它算：明文，加密声明是明文的 keyed hash，同键重提才认得出同一份输入。
    pub identity: Bytes,
    /// 加密前的输入；`TestApp::submissions` 按它解回提交的值。
    pub plain: Bytes,
}

impl TaskService {
    /// `Submit` builder `.await` 时的入口：按 `trigger` 接纳一个 Task 实例。
    /// admission 已关闭、输入超过声明上限、幂等键冲突、排队超时、结果保留区已满或存储失败时返回 [`TaskSubmitError`]。
    pub(crate) async fn admit<T: TaskSpec>(
        &self,
        task: T,
        trigger: InstanceTrigger,
        options: TaskOptions,
    ) -> Result<TaskHandle<T>, TaskSubmitError> {
        let prepared = self
            .prepare(&task, trigger, options)
            .map_err(|error| self.fail(error))?;
        let actor = kxed_core::audit::current_actor();
        let Prepared {
            options,
            runner,
            timing,
            payload,
            identity,
            plain,
        } = prepared;
        #[cfg(feature = "testing")]
        let recorded = timing.recorded(T::NAME, &plain, &options);
        let _ = plain;
        let handle = match self.inner.durable.get() {
            Some(durable) => {
                self.submit_stored::<T>(durable, (payload, identity), timing, options, actor)
                    .await?
            }
            None => {
                let admission_deadline =
                    crate::runtime::deadline_after(self.inner.settings.admission_timeout);
                let admitted = admit_encoded_root(
                    &self.inner.runtime,
                    EncodedRoot {
                        fixed_id: None,
                        kind: T::KEY,
                        name: T::NAME,
                        version: T::VERSION,
                        type_id: TypeId::of::<T>(),
                        payload,
                        runner,
                        origin: TaskOrigin::Instance(timing.trigger),
                        scheduled: timing.scheduled,
                        due: timing.due,
                        deadline: timing.deadline,
                        context_deadline: timing.context_deadline,
                        options,
                        durable: None,
                        attempt: 0,
                        actor,
                        trace: crate::runtime::RunTrace::submitted(timing.due),
                    },
                    admission_deadline,
                )
                .await
                .map_err(|error| self.fail(error))?;
                self.make_handle(admitted.entry)
            }
        };
        #[cfg(feature = "testing")]
        crate::testing::submitted(&recorded);
        Ok(handle)
    }

    /// 普通提交与事务内提交共用的声明、trigger、options 校验与有界编码，必须在 TaskId 分配之前做完。
    pub(super) fn prepare<T: TaskSpec>(
        &self,
        task: &T,
        trigger: InstanceTrigger,
        options: TaskOptions,
    ) -> Result<Prepared, TaskSubmitError> {
        self.check_external_admission()?;
        self.check_linked_cancellation(&options)?;
        let options = options
            .resolve_for::<T>()
            .and_then(|options| options.validate().map(|()| options))?;
        let runner = self
            .inner
            .registry
            .runner::<T>()
            .ok_or(TaskSubmitError::NoExecutor)?;
        let timing = Timing::new(trigger, &options, &self.inner.settings)?;
        let durable = self.inner.durable.get().is_some();
        if !durable && options.exclusive().is_some() {
            return Err(crate::TaskOptionsError::ExclusiveNeedsStorage.into());
        }
        if !durable && !options.followers().is_empty() {
            return Err(crate::TaskOptionsError::ChainNeedsStorage.into());
        }
        if !durable && options.unique().is_some() {
            return Err(crate::TaskOptionsError::UniqueNeedsStorage.into());
        }
        if durable
            && T::MODE == crate::TaskMode::Normal
            && !self
                .inner
                .runtime
                .result_pool
                .accepts(options.result_limit())
        {
            return Err(TaskSubmitError::TooLarge);
        }
        if durable
            && runner.child_spec().is_some_and(|child| {
                !crate::durable::graph::capacity::accepts(
                    &self.inner.settings,
                    T::MAX_ENCODED_INPUT_BYTES,
                    T::MAX_ENCODED_RESULT_BYTES,
                    &child,
                )
            })
        {
            return Err(TaskSubmitError::TooLarge);
        }
        // 内存 scheduling 资格覆盖 At/After timer 与 Map/MapReduce coordinator，
        // 不只是 Cron 触发归属；判定必须在 encode 与 TaskId 分配之前做完。
        if !self.inner.settings.scheduling_enabled
            && !durable
            && (timing.scheduled || T::MODE != crate::TaskMode::Normal)
        {
            return Err(TaskSubmitError::NoExecutor);
        }
        let route_limit = if timing.scheduled {
            self.inner
                .settings
                .scheduled_bytes
                .min(self.inner.settings.ready_bytes)
        } else {
            self.inner.settings.ready_bytes
        };
        let payload_limit = route_limit.min(T::MAX_ENCODED_INPUT_BYTES);
        let rejected = |error| match error {
            PayloadError::TooLarge => TaskSubmitError::TooLarge,
            PayloadError::Invalid => TaskSubmitError::Serialization,
        };
        let plain =
            std::panic::catch_unwind(AssertUnwindSafe(|| encode_payload(task, payload_limit)))
                .map_err(|_| TaskSubmitError::Serialization)?
                .map_err(rejected)?;
        let app = &self.inner.runtime.app;
        let (payload, identity) = match durable {
            true => (
                crate::sealed::seal::<T>(app, plain.clone(), payload_limit).map_err(rejected)?,
                crate::sealed::identity::<T>(app, &plain).map_err(rejected)?,
            ),
            false => (plain.clone(), plain.clone()),
        };
        Ok(Prepared {
            options,
            runner,
            timing,
            payload,
            identity,
            plain,
        })
    }

    pub(super) fn check_external_admission(&self) -> Result<(), TaskSubmitError> {
        if kxed_core::execution_origin() == kxed_core::ExecutionOrigin::EventHandler {
            return Err(TaskSubmitError::ForbiddenOrigin);
        }
        // 启动屏障未提交前一律拒绝，且必须早于 encode 与 TaskId 分配：
        // rollback 会把整张图拆掉，这时接纳的业务没有任何人负责收尾。
        if !self.inner.runtime.is_activated() {
            return Err(TaskSubmitError::Closed);
        }
        if !self.inner.runtime.external_open.load(Ordering::Acquire) {
            return Err(TaskSubmitError::Closed);
        }
        Ok(())
    }

    pub(super) fn check_linked_cancellation(
        &self,
        options: &TaskOptions,
    ) -> Result<(), TaskSubmitError> {
        if options
            .cancellation()
            .is_some_and(crate::CancellationToken::is_cancelled)
        {
            return Err(TaskSubmitError::CancelledBeforeAdmission);
        }
        Ok(())
    }
}
