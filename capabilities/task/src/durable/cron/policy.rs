use super::template::Template;
use crate::storage::{StoredCronSchedule, TaskStore, TaskStoreError};
use crate::{CronMisfire, CronOverlap};
use std::sync::Arc;
use std::time::Duration;

/// 游标到期时这一步怎样推进；判定只读存储，写入仍由游标比较互斥，并发的进程至多一个推进成功。
pub(super) enum Step {
    /// 触发这个时刻的 occurrence；晚于游标时先跳过其间的积压。
    Fire(i64),
    /// 不触发，游标移到给定时刻；`None` 表示计划已没有后续 occurrence。
    Skip(Option<i64>),
    /// 游标原地不动，等上一次 occurrence 结束。
    Wait,
}

pub(super) struct Clock {
    pub now: i64,
    pub timeout: Duration,
    pub grace: Duration,
}

pub(super) async fn step(
    store: &Arc<dyn TaskStore>,
    template: &Template,
    schedule: &StoredCronSchedule,
    cursor: i64,
    clock: &Clock,
) -> Result<Step, TaskStoreError> {
    let overlap = template.overlap();
    if overlap != CronOverlap::Allow && running(store, schedule, clock.timeout).await? {
        if overlap == CronOverlap::Queue {
            return Ok(Step::Wait);
        }
        let latest = template.latest_until(cursor, clock.now)?;
        return Ok(Step::Skip(template.next_after(latest)?));
    }
    Ok(match template.misfire() {
        CronMisfire::CatchUp => Step::Fire(cursor),
        CronMisfire::Latest => Step::Fire(template.latest_until(cursor, clock.now)?),
        CronMisfire::Skip => {
            let latest = template.latest_until(cursor, clock.now)?;
            let grace = i64::try_from(clock.grace.as_millis()).unwrap_or(i64::MAX);
            if clock.now.saturating_sub(latest) > grace {
                Step::Skip(template.next_after(latest)?)
            } else {
                Step::Fire(latest)
            }
        }
    })
}

/// 只看这一代次最近一次 occurrence：同一代次内 overlap 让更早的必然已结束；
/// 沿用游标的替换之后，上一代次仍在执行的 occurrence 不在查询范围，见 SPEC 第 7.5 节。
async fn running(
    store: &Arc<dyn TaskStore>,
    schedule: &StoredCronSchedule,
    timeout: Duration,
) -> Result<bool, TaskStoreError> {
    let unavailable = |_| TaskStoreError::Unavailable;
    let latest = store.latest_cron_occurrence(schedule.admission.id, schedule.incarnation);
    let Some(latest) = tokio::time::timeout(timeout, latest)
        .await
        .map_err(unavailable)??
    else {
        return Ok(false);
    };
    let settled = tokio::time::timeout(timeout, store.settled_among(vec![latest.task_id]))
        .await
        .map_err(unavailable)??;
    Ok(!settled.contains(&latest.task_id))
}
