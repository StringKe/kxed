mod admit;
#[cfg(feature = "testing")]
mod clock;
mod declare;
mod handoff;
mod list;
mod pause;
#[cfg(test)]
mod pause_tests;
mod reconcile;
mod stored;
mod trigger;

use super::{ServiceInner, TaskService};
use crate::task::codec::{PayloadError, encode_payload};
use crate::task::cron::CronControl;
use crate::task::cron::protocol::{CronCancelStart, CronInsert};
use crate::task::metrics::CronCancelResult;
use crate::task::registry::ErasedRunner;
use crate::task::runtime::CronRecord;
use crate::task::{
    CronCancelOutcome, CronControlError, CronHandle, CronLookupError, CronOccurrence,
    CronOccurrenceCursor, CronReadError, CronSchedule, CronScheduleError, MAX_CRON_OCCURRENCE_PAGE,
    TaskOptions, TaskSpec, TaskSubmitError,
};
use admit::CronTemplateInput;
use bytes::Bytes;
use std::any::TypeId;
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::Ordering;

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
                task: T::NAME,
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
        let options = TaskOptions::declared_for(task)?.validate_cron_for::<T>()?;
        if self.inner.durable.get().is_none() {
            if options.exclusive().is_some() {
                return Err(CronScheduleError::InvalidOptions(
                    crate::task::TaskOptionsError::ExclusiveNeedsStorage,
                ));
            }
            if options.unique().is_some() {
                return Err(CronScheduleError::InvalidOptions(
                    crate::task::TaskOptionsError::UniqueNeedsStorage,
                ));
            }
        }
        let runner = self
            .inner
            .registry
            .runner::<T>()
            .ok_or(CronScheduleError::NoExecutor)?;
        if self.inner.durable.get().is_some()
            && runner.child_spec().is_some_and(|child| {
                !crate::task::durable::graph::capacity::accepts(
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
    pub async fn lookup_cron<T: TaskSpec>(
        &self,
        id: impl crate::task::IntoCronScheduleId,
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
            .get(id)
            .ok_or(CronLookupError::NotFound)?;
        if record.kind != T::KEY || record.type_id != TypeId::of::<T>() {
            return Err(CronLookupError::TypeMismatch {
                expected_kind: T::KEY,
                actual_kind: record.kind,
            });
        }
        if record.task != T::NAME || record.version != T::VERSION {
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
            crate::task::TriggerError::CronPolicyNeedsStorage,
        ));
    }
    Ok(())
}

fn local_record(inserted: CronInsert) -> Result<Arc<CronRecord>, CronScheduleError> {
    match inserted {
        CronInsert::Fresh(record) | CronInsert::Present(record) => Ok(record),
        // 本机代次在同一锁区间内按本地高水位推导，若仍命中已取消则说明状态被并发改写。
        CronInsert::Cancelled(_) => Err(CronScheduleError::AdmissionTimeout),
    }
}

struct LocalCronControl<T> {
    owner: Arc<ServiceInner>,
    record: Arc<CronRecord>,
    marker: PhantomData<T>,
}

impl<T: TaskSpec> CronControl<T> for LocalCronControl<T> {
    /// 先停用本机记录并写入待确认墓碑，再向全集群扇出取消；扇出未全部应答时返回 `Unavailable` 并交由后台幂等重试。
    fn cancel(&self) -> crate::task::TaskFuture<'_, Result<CronCancelOutcome, CronControlError>> {
        Box::pin(async move {
            let shared = &self.owner.runtime;
            if shared.done.load(Ordering::Acquire) {
                return Err(CronControlError::Closed);
            }
            let start = shared.cron.begin_cancel(&self.record, &shared.metrics);
            let (incarnation, killed_live) = match start {
                CronCancelStart::Superseded | CronCancelStart::Settled => {
                    return Ok(CronCancelOutcome::AlreadyCancelled);
                }
                CronCancelStart::Pending {
                    incarnation,
                    killed_live,
                } => (incarnation, killed_live),
            };
            if killed_live {
                shared
                    .metrics
                    .record_occurrence(crate::task::metrics::CronOccurrenceOutcome::Cancelled);
            }
            let settled = shared
                .cron
                .cancel_round(
                    shared.cron_placement.as_ref(),
                    self.owner.settings.control_timeout(),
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
            // 仅当本轮实际停用了活跃 record 时返回 `Cancelled`，因永久准入失败已停用的返回 `AlreadyCancelled`。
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
    ) -> crate::task::TaskFuture<'_, Result<Vec<CronOccurrence<T>>, CronReadError>> {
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
                    let entry = self.owner.runtime.get(occurrence.task_id)?;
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
