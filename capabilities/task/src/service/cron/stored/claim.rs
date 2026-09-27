use crate::durable::cron::template::Template;
use crate::durable::DurableRuntime;
use crate::service::TaskService;
use crate::storage::{CronOccurrenceQuery, TaskStoreError};
use crate::{CronOccurrenceId, CronScheduleError, CronScheduleId, MAX_CRON_OCCURRENCE_PAGE};
use tokio::time::Instant;

pub(super) struct Claimed {
    pub id: CronScheduleId,
    pub incarnation: [u8; 16],
    pub now: i64,
    pub planned: i64,
}

impl TaskService {
    /// 取消前读到的旧游标可能已被并发 advance 触发；取消后旧代次的 occurrence 不再增加，
    /// 起点排在它们之后，同一 scheduled instant 不会在新代次再触发一次。
    pub(super) async fn claimed_first(
        &self,
        durable: &DurableRuntime,
        deadline: Instant,
        template: &Template,
        claimed: Claimed,
    ) -> Result<i64, CronScheduleError> {
        let unknown = || CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(claimed.id));
        // 快照之前提交的 occurrence 都早于旧游标且不晚于 now，比两者都晚的只可能来自竞争的 advance。
        let from = claimed.now.min(claimed.planned.saturating_sub(1));
        let mut after = CronOccurrenceId::new(claimed.id, from);
        loop {
            let query = CronOccurrenceQuery {
                id: claimed.id,
                incarnation: claimed.incarnation,
                after: Some(after),
                limit: MAX_CRON_OCCURRENCE_PAGE,
            };
            let page = tokio::time::timeout_at(deadline, durable.store.cron_occurrences(query))
                .await
                .map_err(|_| unknown())?
                .map_err(|_| unknown())?;
            let Some(last) = page.last() else {
                break;
            };
            after = last.id;
            if page.len() < MAX_CRON_OCCURRENCE_PAGE {
                break;
            }
        }
        if after.scheduled_unix_millis() == from {
            return Ok(claimed.planned);
        }
        Self::first_after(template, after.scheduled_unix_millis()).map_err(|_| unknown())
    }

    pub(super) fn first_after(template: &Template, after: i64) -> Result<i64, CronScheduleError> {
        template
            .next_after(after)
            .map_err(CronScheduleError::Storage)?
            .ok_or(CronScheduleError::InvalidSchedule(
                crate::TriggerError::CronNoFuture,
            ))
    }
}
