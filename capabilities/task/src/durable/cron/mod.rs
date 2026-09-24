use crate::metrics::CronOccurrenceOutcome;
use crate::registry::Registry;
use crate::runtime::RuntimeShared;
use crate::storage::{CronAdvance, CronScan, TaskStore, TaskStoreError};
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(crate) mod template;

pub(super) async fn tick(
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    registry: Arc<Registry>,
    signals: Arc<super::signals::Signals>,
) -> Result<(), TaskStoreError> {
    let declarations = registry.stored_declarations(None);
    if declarations.is_empty() {
        return Ok(());
    }
    let timeout = shared.settings.control_deadline;
    let request = CronScan {
        declarations,
        limit: shared.settings.cron_scan_limit,
    };
    let due = tokio::time::timeout(timeout, store.scan_cron(request))
        .await
        .map_err(|_| TaskStoreError::Unavailable)??;
    for mut schedule in due.schedules {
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
            if !shared.external_open.load(Ordering::Acquire)
                || shared.stopping.load(Ordering::Acquire)
            {
                return Ok(());
            }
            let Some(scheduled) = schedule
                .next_due_unix_millis
                .filter(|next| *next <= due.now_unix_millis)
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
    }
    Ok(())
}
