use crate::metrics::{CronOccurrenceOutcome, StorageOperation};
use crate::registry::Registry;
use crate::runtime::RuntimeShared;
use crate::storage::{
    CronAdvance, CronScan, StoredCronSchedule, TaskStore, TaskStoreError, MAX_CRON_SCAN_EXCLUDED,
};
use crate::CronScheduleId;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::time::Instant;

pub(crate) mod template;

type ScheduleKey = (CronScheduleId, [u8; 16]);

/// 无法解释的计划与持有租约到期的记录一样按租期退避，不在每个轮询间隔重复报错。
#[derive(Default)]
pub(super) struct Skipped(Mutex<HashMap<ScheduleKey, Instant>>);

impl Skipped {
    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<ScheduleKey, Instant>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }
}

pub(super) async fn tick(
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    registry: Arc<Registry>,
    signals: Arc<super::signals::Signals>,
    skipped: Arc<Skipped>,
) -> Result<(), TaskStoreError> {
    let declarations = registry.stored_declarations(None);
    if declarations.is_empty() {
        return Ok(());
    }
    let timeout = shared.settings.control_deadline;
    let now = Instant::now();
    let excluded = {
        let mut held = skipped.held();
        held.retain(|_, until| *until > now);
        held.keys().copied().collect()
    };
    let request = CronScan {
        declarations,
        limit: shared.settings.cron_scan_limit,
        excluded,
    };
    let due = tokio::time::timeout(timeout, store.scan_cron(request))
        .await
        .map_err(|_| TaskStoreError::Unavailable)??;
    for key in due.corrupt {
        skip(&skipped, &shared, key, now);
        shared.metrics.record_cron_corrupt();
        tracing::error!(schedule_id = %key.0, incarnation = %const_hex::encode(key.1), "Cron schedule row is corrupt and skipped");
    }
    for schedule in due.schedules {
        let key = (schedule.admission.id, schedule.incarnation);
        match occurrences(
            &store,
            &shared,
            &registry,
            &signals,
            schedule,
            due.now_unix_millis,
        )
        .await
        {
            Err(error @ (TaskStoreError::Unavailable | TaskStoreError::CronCommitUnknown(_))) => {
                return Err(error)
            }
            // 滚动升级改了模板上限或声明时只有这一条计划无法解释，其余计划与本机执行器照常运行。
            Err(error) => {
                skip(&skipped, &shared, key, now);
                shared.metrics.record_storage_error(StorageOperation::Cron);
                tracing::error!(schedule_id = %key.0, %error, "Cron schedule skipped");
            }
            Ok(()) => {}
        }
        if !shared.external_open.load(Ordering::Acquire) || shared.stopping.load(Ordering::Acquire)
        {
            break;
        }
    }
    Ok(())
}

fn skip(skipped: &Skipped, shared: &RuntimeShared, key: ScheduleKey, now: Instant) {
    let mut held = skipped.held();
    if held.len() < MAX_CRON_SCAN_EXCLUDED {
        held.insert(key, now + shared.settings.storage_lease_duration);
    }
}

async fn occurrences(
    store: &Arc<dyn TaskStore>,
    shared: &RuntimeShared,
    registry: &Registry,
    signals: &super::signals::Signals,
    mut schedule: StoredCronSchedule,
    now_unix_millis: i64,
) -> Result<(), TaskStoreError> {
    let timeout = shared.settings.control_deadline;
    let template = template::Template::decode(&schedule.admission.input)?;
    let declaration = &schedule.admission.task_type;
    let target = registry
        .cron_target(declaration.kind, &declaration.identity, declaration.version)
        .ok_or(TaskStoreError::CorruptRecord)?;
    if target.runner.mode() != template.mode
        || template.payload.len() > target.max_input_bytes
        || template.options()?.max_encoded_result_bytes() > target.max_result_bytes
        || template.id(&declaration.identity, declaration.version)? != schedule.admission.id
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    for _ in 0..shared.settings.cron_catch_up_limit {
        if !shared.external_open.load(Ordering::Acquire) || shared.stopping.load(Ordering::Acquire)
        {
            return Ok(());
        }
        let Some(scheduled) = schedule
            .next_due_unix_millis
            .filter(|next| *next <= now_unix_millis)
        else {
            break;
        };
        let now = tokio::time::timeout(timeout, store.clock_unix_millis())
            .await
            .map_err(|_| TaskStoreError::Unavailable)??;
        let next = template.next_after(scheduled)?;
        let advance = CronAdvance {
            id: schedule.admission.id,
            incarnation: schedule.incarnation,
            scheduled_unix_millis: scheduled,
            next_due_unix_millis: next,
            task: template.task(&schedule, scheduled, now)?,
            retention: shared.settings.result_ttl,
        };
        let accepted = tokio::time::timeout(timeout, store.advance_cron(advance))
            .await
            .map_err(|_| TaskStoreError::CronCommitUnknown(schedule.admission.id))??;
        if !accepted {
            break;
        }
        signals.admitted(template.mode);
        shared
            .metrics
            .record_occurrence(CronOccurrenceOutcome::Accepted);
        schedule.next_due_unix_millis = next;
    }
    Ok(())
}
