mod admit;
mod declare;
mod handoff;
mod list;
mod reconcile;
mod stored;
mod trigger;

use super::{ServiceInner, TaskService};
use crate::codec::{encode_payload, PayloadError};
use crate::cron::protocol::{CronCancelStart, CronInsert};
use crate::cron::CronControl;
use crate::metrics::CronCancelResult;
use crate::registry::ErasedRunner;
use crate::runtime::CronRecord;
use crate::{
    CronCancelOutcome, CronControlError, CronHandle, CronLookupError, CronOccurrence,
    CronOccurrenceCursor, CronReadError, CronSchedule, CronScheduleError, TaskOptions, TaskSpec,
    TaskSubmitError, MAX_CRON_OCCURRENCE_PAGE,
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
    /// 按内容去重的计划；每次 occurrence 的优先级、重试与上限都取 `T` 的声明。
    pub async fn schedule_cron<T: TaskSpec>(
        &self,
        schedule: CronSchedule,
        task: T,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        let (options, runner, payload) = self.prepare_cron(&task)?;
        if let Some(durable) = self.inner.durable.get() {
            return self
                .schedule_stored::<T>(durable, payload, schedule, options)
                .await;
        }
        reject_memory_policy(&schedule)?;
        let inserted = self
            .insert_cron_template(CronTemplateInput {
                kind: T::KEY,
                identity: T::NAME,
                version: T::VERSION,
                type_id: TypeId::of::<T>(),
                expression: Arc::from(schedule.normalized()),
                payload,
                runner,
                options,
                incarnation: None,
                label: None,
            })
            .await?;
        let record = local_record(inserted)?;
        self.publish_new_schedule(&record).await?;
        Ok(self.make_cron_handle(record))
    }

    /// 两种计划入口共用的准入、选项与载荷检查，必须先于任何存储写入完成。
    fn prepare_cron<T: TaskSpec>(
        &self,
        task: &T,
    ) -> Result<(TaskOptions, Arc<dyn ErasedRunner>, Bytes), CronScheduleError> {
        self.check_cron_admission()?;
        let options = TaskOptions::default().validate_cron_for::<T>()?;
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
            std::panic::catch_unwind(AssertUnwindSafe(|| encode_payload(task, payload_limit)))
                .map_err(|_| CronScheduleError::Serialization)?
                .map_err(|error| match error {
                    PayloadError::TooLarge => CronScheduleError::TooLarge,
                    PayloadError::Invalid => CronScheduleError::Serialization,
                })?;
        Ok((options, runner, payload))
    }

    /// 按 id 或它的文本回查：文本不合法返回 `InvalidId`，类型不符与不存在同为 404。
    pub async fn lookup_schedule<T: TaskSpec>(
        &self,
        id: impl crate::IntoCronScheduleId,
    ) -> Result<CronHandle<T>, CronLookupError> {
        let id = id
            .into_cron_schedule_id()
            .map_err(CronLookupError::InvalidId)?;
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
        if record.identity != T::NAME || record.version != T::VERSION {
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

/// 内存计划经宣告协议只传表达式，对端无从得知策略；静默按缺省执行会让声明失效，所以直接拒绝。
fn reject_memory_policy(schedule: &CronSchedule) -> Result<(), CronScheduleError> {
    if schedule.has_policy() {
        return Err(CronScheduleError::InvalidSchedule(
            crate::TriggerError::CronPolicyNeedsStorage,
        ));
    }
    Ok(())
}

fn local_record(inserted: CronInsert) -> Result<Arc<CronRecord>, CronScheduleError> {
    match inserted {
        CronInsert::Fresh(record) | CronInsert::Present(record) => Ok(record),
        // 本机代次由本地高水位在插入的同一个锁区间里推导，按构造严格高于
        // 任何本地已知的取消。真撞上说明本地状态被并发改写，fail-closed。
        CronInsert::Cancelled(_) => Err(CronScheduleError::AdmissionTimeout),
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
