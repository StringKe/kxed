mod admit;
mod handoff;
mod list;
mod stored;

use super::{ServiceInner, TaskService};
use crate::codec::encode_bounded;
use crate::cron::protocol::{CronCancelStart, CronInsert};
use crate::cron::CronControl;
use crate::metrics::CronCancelResult;
use crate::registry::ErasedRunner;
use crate::runtime::CronRecord;
use crate::{
    CronCancelOutcome, CronControlError, CronHandle, CronLookupError, CronOccurrence,
    CronOccurrenceCursor, CronReadError, CronSchedule, CronScheduleError, CronScheduleId,
    TaskOptions, TaskSpec, TaskSubmitError, MAX_CRON_OCCURRENCE_PAGE,
};
use admit::CronTemplateInput;
use bytes::Bytes;
use std::any::TypeId;
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::Arc;

mod cancel;

impl TaskService {
    pub async fn schedule_cron<T: TaskSpec>(
        &self,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        let (options, runner, payload) = self.prepare_cron(&task, options)?;
        if let Some(durable) = self.inner.durable.get() {
            return self
                .schedule_stored::<T>(durable, payload, schedule, options)
                .await;
        }
        let inserted = self
            .insert_cron_template(CronTemplateInput {
                kind: T::KEY,
                identity: T::IDENTITY,
                version: T::VERSION,
                type_id: TypeId::of::<T>(),
                expression: Arc::from(schedule.normalized()),
                payload,
                runner,
                options,
                incarnation: None,
            })
            .await?;
        let record = match inserted {
            CronInsert::Fresh(record) | CronInsert::Present(record) => record,
            // 本机代次由本地高水位在插入的同一个锁区间里推导，按构造严格高于
            // 任何本地已知的取消。真撞上说明本地状态被并发改写，fail-closed。
            CronInsert::Cancelled(_) => return Err(CronScheduleError::AdmissionTimeout),
        };
        self.publish_new_schedule(&record).await?;
        Ok(self.make_cron_handle(record))
    }

    /// 按名字对账的计划：同名计划的表达式、payload 或 options 变了就在同一个 id 上原子替换旧计划，不与之并存。
    /// 显式内存模式没有可对账的持久记录，退化为 `schedule_cron`。
    pub async fn declare_cron<T: TaskSpec>(
        &self,
        name: &str,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        if name.is_empty() || name.len() > crate::MAX_CRON_NAME_BYTES {
            return Err(CronScheduleError::InvalidName);
        }
        let Some(durable) = self.inner.durable.get() else {
            return self.schedule_cron(task, schedule, options).await;
        };
        let (options, _, payload) = self.prepare_cron(&task, options)?;
        self.declare_stored::<T>(durable, name, payload, schedule, options)
            .await
    }

    /// 两种计划入口共用的准入、选项与载荷检查，必须先于任何存储写入完成。
    fn prepare_cron<T: TaskSpec>(
        &self,
        task: &T,
        options: TaskOptions,
    ) -> Result<(TaskOptions, Arc<dyn ErasedRunner>, Bytes), CronScheduleError> {
        self.check_cron_admission()?;
        let options = options.validate_cron_for::<T>()?;
        let runner = self
            .inner
            .registry
            .runner::<T>()
            .ok_or(CronScheduleError::NoExecutor)?;
        if self.inner.durable.get().is_some()
            && runner.child_spec().is_some_and(|child| {
                !crate::durable::graph::capacity::accepts(
                    &self.inner.settings,
                    T::MAX_ENCODED_INPUT_BYTES,
                    T::MAX_ENCODED_RESULT_BYTES,
                    &child,
                )
            })
        {
            return Err(CronScheduleError::TooLarge);
        }
        let payload_limit = self
            .inner
            .settings
            .scheduled_bytes
            .min(T::MAX_ENCODED_INPUT_BYTES);
        let payload =
            std::panic::catch_unwind(AssertUnwindSafe(|| encode_bounded(task, payload_limit)))
                .map_err(|_| CronScheduleError::Serialization)?
                .map_err(|error| match error {
                    postcard::Error::SerializeBufferFull => CronScheduleError::TooLarge,
                    _ => CronScheduleError::Serialization,
                })?;
        Ok((options, runner, payload))
    }

    pub async fn lookup_schedule<T: TaskSpec>(
        &self,
        id: CronScheduleId,
    ) -> Result<CronHandle<T>, CronLookupError> {
        if let Some(durable) = self.inner.durable.get() {
            return self.lookup_stored_cron(durable, id).await;
        }
        let record = self
            .inner
            .runtime
            .cron
            .lookup(id)
            .ok_or(CronLookupError::NotFound)?;
        if record.kind != T::KEY || record.type_id != TypeId::of::<T>() {
            return Err(CronLookupError::TypeMismatch {
                expected_kind: T::KEY,
                actual_kind: record.kind,
            });
        }
        if record.identity != T::IDENTITY || record.version != T::VERSION {
            return Err(CronLookupError::SchemaMismatch);
        }
        Ok(self.make_cron_handle(record))
    }

    pub(super) fn make_cron_handle<T: TaskSpec>(&self, record: Arc<CronRecord>) -> CronHandle<T> {
        let id = record.id;
        let control: Arc<dyn CronControl<T>> = Arc::new(LocalCronControl::<T> {
            owner: self.inner.clone(),
            record,
            marker: PhantomData,
        });
        CronHandle::new(id, control)
    }

    pub(super) fn check_cron_admission(&self) -> Result<(), CronScheduleError> {
        self.check_external_admission()
            .map_err(|error| match error {
                TaskSubmitError::ForbiddenOrigin => CronScheduleError::ForbiddenOrigin,
                _ => CronScheduleError::Closed,
            })
    }
}

struct LocalCronControl<T> {
    owner: Arc<ServiceInner>,
    record: Arc<CronRecord>,
    marker: PhantomData<T>,
}

impl<T: TaskSpec> CronControl<T> for LocalCronControl<T> {
    /// 取消先在本机落地，再向全集群扇出这一代次。扇出没收齐就返回
    /// `Unavailable`：本机已经不再触发，tombstone 留在 pending，重试与后台
    /// 重跑轮次都是幂等的，调用方拿到 `Ok` 才代表全集群确认。
    fn cancel(&self) -> crate::TaskFuture<'_, Result<CronCancelOutcome, CronControlError>> {
        Box::pin(async move {
            let shared = &self.owner.runtime;
            if shared.done.load(Ordering::Acquire) {
                return Err(CronControlError::Closed);
            }
            let start = shared.cron.begin_cancel(&self.record, &shared.metrics);
            let (incarnation, killed_live) = match start {
                CronCancelStart::Superseded | CronCancelStart::Settled => {
                    return Ok(CronCancelOutcome::AlreadyCancelled)
                }
                CronCancelStart::Pending {
                    incarnation,
                    killed_live,
                } => (incarnation, killed_live),
            };
            if killed_live {
                shared
                    .metrics
                    .record_occurrence(crate::metrics::CronOccurrenceOutcome::Cancelled);
            }
            let settled = shared
                .cron
                .cancel_round(
                    shared.cron_placement.as_ref(),
                    self.owner.settings.control_deadline(),
                    self.record.id,
                    incarnation,
                )
                .await;
            if !settled {
                shared
                    .metrics
                    .record_cron_cancel(CronCancelResult::Unavailable);
                return Err(CronControlError::Unavailable);
            }
            shared.metrics.record_cron_cancel(CronCancelResult::Settled);
            // 只有「这一轮真的停掉过一条活 record」才配叫 `Cancelled`：被
            // admission 永久失败杀掉的 schedule 早就不在跑了。
            Ok(
                match shared.cron.settle_cancel(self.record.id, incarnation) {
                    Some(true) => CronCancelOutcome::Cancelled,
                    Some(false) | None => CronCancelOutcome::AlreadyCancelled,
                },
            )
        })
    }

    fn occurrences(
        &self,
        cursor: CronOccurrenceCursor,
        limit: usize,
    ) -> crate::TaskFuture<'_, Result<Vec<CronOccurrence<T>>, CronReadError>> {
        Box::pin(async move {
            if !(1..=MAX_CRON_OCCURRENCE_PAGE).contains(&limit) {
                return Err(CronReadError::InvalidLimit);
            }
            let after = match cursor {
                CronOccurrenceCursor::Start => None,
                CronOccurrenceCursor::After(id) if id.schedule_id() == self.record.id => Some(id),
                CronOccurrenceCursor::After(_) => return Err(CronReadError::InvalidCursor),
            };
            let service = TaskService {
                inner: self.owner.clone(),
            };
            let occurrences = self
                .record
                .occurrences()
                .into_iter()
                .filter(|occurrence| after.is_none_or(|after| occurrence.id > after))
                .filter_map(|occurrence| {
                    let entry = self.owner.runtime.lookup(occurrence.task_id)?;
                    Some(CronOccurrence::new(
                        occurrence.id,
                        service.make_handle(entry),
                    ))
                })
                .take(limit)
                .collect();
            Ok(occurrences)
        })
    }
}
