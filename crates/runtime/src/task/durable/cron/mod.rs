use crate::task::CronScheduleId;
use crate::task::metrics::{CronOccurrenceOutcome, StorageOperation};
use crate::task::registry::Registry;
use crate::task::runtime::RuntimeShared;
use crate::task::storage::{
    CronAdvance, CronScan, MAX_CRON_SCAN_EXCLUDED, StoredCronSchedule, TaskStore, TaskStoreError,
};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::time::Instant;

mod policy;
pub(crate) mod template;
#[cfg(test)]
mod tests;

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
    let timeout = shared.settings.control_timeout();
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
        skip(&skipped, key, now + shared.settings.storage_lease_duration);
        shared.metrics.record_cron_corrupt();
        tracing::error!(schedule_id = %key.0, incarnation = %const_hex::encode(key.1), "Cron schedule row is corrupt and skipped");
    }
    // 单条计划的瞬时失败不放弃整页，否则排在前面的一条卡住会让其后的计划每轮都触发不到；连续两条失败才视为存储不可用。
    let mut transient = None;
    let mut consecutive = 0;
    for schedule in due.schedules {
        let key = (schedule.admission.id, schedule.incarnation);
        if shared.cron.is_paused(schedule.admission.id) {
            consecutive = 0;
            skip(&skipped, key, now + shared.settings.storage_poll_interval());
            continue;
        }
        match occurrences(
            &store,
            &shared,
            &registry,
            &signals,
            schedule,
            due.now_unix_ms,
        )
        .await
        {
            Err(
                error @ (TaskStoreError::Unavailable
                | TaskStoreError::Overloaded
                | TaskStoreError::CronCommitUnknown(_)),
            ) => {
                transient.get_or_insert(error);
                consecutive += 1;
                if consecutive >= 2 {
                    break;
                }
            }
            // 模板超出当前声明上限或无匹配目标时仅跳过并隔离该条计划，其余计划与本机执行器照常运行。
            Err(error) => {
                consecutive = 0;
                skip(&skipped, key, now + shared.settings.storage_lease_duration);
                shared.metrics.record_storage_error(StorageOperation::Cron);
                tracing::error!(schedule_id = %key.0, %error, "Cron schedule skipped");
            }
            // 等待前一次触发结束的计划游标保持在当前时刻以内，会占满按游标升序的扫描页，因此隔一个轮询间隔再扫描。
            Ok(Progress::Waiting) => {
                consecutive = 0;
                skip(&skipped, key, now + shared.settings.storage_poll_interval());
            }
            Ok(Progress::Advanced) => consecutive = 0,
        }
        if !shared.external_open.load(Ordering::Acquire)
            || shared.is_task_draining()
            || shared.stopping.load(Ordering::Acquire)
        {
            break;
        }
    }
    transient.map_or(Ok(()), Err)
}

fn skip(skipped: &Skipped, key: ScheduleKey, until: Instant) {
    let mut held = skipped.held();
    if held.len() < MAX_CRON_SCAN_EXCLUDED {
        held.insert(key, until);
    }
}

enum Progress {
    Advanced,
    Waiting,
}

async fn occurrences(
    store: &Arc<dyn TaskStore>,
    shared: &RuntimeShared,
    registry: &Registry,
    signals: &super::signals::Signals,
    mut schedule: StoredCronSchedule,
    now_unix_ms: i64,
) -> Result<Progress, TaskStoreError> {
    let timeout = shared.settings.control_timeout();
    let template = template::Template::decode(&schedule.admission.input)?;
    let declaration = &schedule.admission.task_type;
    let target = registry
        .cron_target(declaration.kind, &declaration.name, declaration.version)
        .ok_or(TaskStoreError::CorruptRecord)?;
    if target.runner.mode() != template.mode
        || template.payload.len() > target.max_input_bytes
        || template.options()?.result_limit() > target.max_result_bytes
        || template.id(&declaration.name, declaration.version)? != schedule.admission.id
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    let clock = policy::Clock {
        now: now_unix_ms,
        timeout,
        grace: shared.settings.cron_misfire_grace,
    };
    let priority = target.runner.priority();
    for _ in 0..shared.settings.cron_catch_up_limit {
        if !shared.external_open.load(Ordering::Acquire)
            || shared.is_task_draining()
            || shared.stopping.load(Ordering::Acquire)
        {
            return Ok(Progress::Advanced);
        }
        let Some(cursor) = schedule
            .next_due_unix_ms
            .filter(|next| *next <= now_unix_ms)
        else {
            break;
        };
        let (scheduled, next, admit) =
            match policy::step(store, &template, &schedule, cursor, &clock).await? {
                policy::Step::Wait => return Ok(Progress::Waiting),
                policy::Step::Skip(next) => (cursor, next, false),
                policy::Step::Fire(at) if at > cursor => {
                    let skipped = (cursor, Some(at), false);
                    if !commit(store, shared, &template, &schedule, skipped, priority).await? {
                        break;
                    }
                    schedule.next_due_unix_ms = Some(at);
                    (at, template.next_after(at)?, true)
                }
                policy::Step::Fire(at) => (at, template.next_after(at)?, true),
            };
        if !commit(
            store,
            shared,
            &template,
            &schedule,
            (scheduled, next, admit),
            priority,
        )
        .await?
        {
            break;
        }
        if admit {
            signals.admitted(template.mode);
        }
        schedule.next_due_unix_ms = next;
    }
    Ok(Progress::Advanced)
}

/// `(计划时刻, 下一个游标, 是否接纳)` 以游标比较提交；跳过的积压只移动游标，按一次 `skipped` 计数。
async fn commit(
    store: &Arc<dyn TaskStore>,
    shared: &RuntimeShared,
    template: &template::Template,
    schedule: &StoredCronSchedule,
    (scheduled, next, admit): (i64, Option<i64>, bool),
    priority: crate::task::TaskPriority,
) -> Result<bool, TaskStoreError> {
    let advance = CronAdvance {
        id: schedule.admission.id,
        incarnation: schedule.incarnation,
        scheduled_unix_ms: scheduled,
        next_due_unix_ms: next,
        task: template.task(schedule, scheduled, priority, shared.settings.result_ttl)?,
        retention: shared.settings.result_ttl,
        admit,
    };
    let deadline = shared.settings.control_timeout();
    let accepted = tokio::time::timeout(deadline, store.advance_cron(advance))
        .await
        .map_err(|_| TaskStoreError::CronCommitUnknown(schedule.admission.id))??;
    if accepted {
        shared.metrics.record_occurrence(if admit {
            CronOccurrenceOutcome::Accepted
        } else {
            CronOccurrenceOutcome::Skipped
        });
    }
    Ok(accepted)
}
