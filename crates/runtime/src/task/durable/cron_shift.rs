//! `TestApp::sync_cron_clock` 的存储适配层：将存储时钟游标加上偏移映射为应用时间，使到期、补跑与 misfire 复用同一套调度逻辑（租约、普通任务到期与保留期不经过此层）。

use super::metered::MeteredStore;
use super::DurableRuntime;
use crate::task::metrics::StorageOperation::Cron;
use crate::task::registry::Registry;
use crate::task::runtime::RuntimeShared;
use crate::task::storage::{
    CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery, CronScan,
    CronStore, StoredCronOccurrence, StoredCronSchedule, TaskStore, TaskStoreError,
};
use crate::task::{CronOccurrenceId, CronScheduleId, TaskFuture, MAX_CRON_SCHEDULE_PAGE};
use kxed_core::audit::Actor;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

pub(crate) struct CronShift {
    inner: Arc<dyn TaskStore>,
    /// 应用时间减存储时间，毫秒；持有读锁的调用期间偏移不会改变，改写偏移与搬移游标在同一把写锁里完成。
    offset_ms: RwLock<i64>,
}

impl CronShift {
    pub(super) fn new(inner: Arc<dyn TaskStore>) -> Self {
        Self {
            inner,
            offset_ms: RwLock::new(0),
        }
    }

    /// 将偏移设为 `to_ms` 并反向平移未取消计划的存储游标以保持应用时间游标不变；经 `replace_cron` 切换至新代次后，已持有的 `CronHandle` 失效且前一代次的触发记录不参与 overlap 判定。
    pub(super) async fn set(&self, to_ms: i64) -> Result<(), TaskStoreError> {
        let mut offset = self.offset_ms.write().await;
        let delta = to_ms.saturating_sub(*offset);
        if delta == 0 {
            return Ok(());
        }
        let mut after = None;
        loop {
            let page = self
                .inner
                .cron_catalog(CronCatalog {
                    tasks: None,
                    after,
                    limit: MAX_CRON_SCHEDULE_PAGE,
                })
                .await?;
            for record in page.iter().filter(|record| !record.cancelled) {
                let Some(cursor) = record.next_due_unix_ms else {
                    continue;
                };
                let mut admission = record.admission.clone();
                admission.first_due_unix_ms = cursor.saturating_sub(delta).max(0);
                let replaced = self
                    .inner
                    .replace_cron(admission, record.incarnation, Some(cursor))
                    .await?;
                // 游标若已被其他进程并发推进，下一轮 tick 会按更新后的偏移重新判定。
                drop(replaced);
            }
            if page.len() < MAX_CRON_SCHEDULE_PAGE {
                *offset = to_ms;
                return Ok(());
            }
            after = page.last().map(|record| record.admission.id);
        }
    }
}

fn up(mut schedule: StoredCronSchedule, offset: i64) -> StoredCronSchedule {
    schedule.next_due_unix_ms = schedule
        .next_due_unix_ms
        .map(|due| due.saturating_add(offset));
    schedule.admission.first_due_unix_ms =
        schedule.admission.first_due_unix_ms.saturating_add(offset);
    schedule
}

fn up_all(schedules: Vec<StoredCronSchedule>, offset: i64) -> Vec<StoredCronSchedule> {
    schedules
        .into_iter()
        .map(|schedule| up(schedule, offset))
        .collect()
}

fn occurrence_id(id: CronOccurrenceId, offset: i64) -> CronOccurrenceId {
    CronOccurrenceId::new(
        id.schedule_id(),
        id.scheduled_unix_ms().saturating_add(offset),
    )
}

fn occurrence_up(occurrence: StoredCronOccurrence, offset: i64) -> StoredCronOccurrence {
    StoredCronOccurrence {
        id: occurrence_id(occurrence.id, offset),
        task_id: occurrence.task_id,
    }
}

impl CronStore for MeteredStore {
    fn clock_unix_ms(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        Box::pin(async move {
            let offset = self.shift.offset_ms.read().await;
            let now = self.time(Cron, self.inner.clock_unix_ms()).await?;
            Ok(now.saturating_add(*offset))
        })
    }

    fn register_cron(
        &self,
        mut schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        Box::pin(async move {
            let guard = self.shift.offset_ms.read().await;
            let offset = *guard;
            schedule.first_due_unix_ms = schedule.first_due_unix_ms.saturating_sub(offset);
            let stored = self.time(Cron, self.inner.register_cron(schedule)).await?;
            Ok(up(stored, offset))
        })
    }

    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            let offset = self.shift.offset_ms.read().await;
            let stored = self.time(Cron, self.inner.get_cron(id)).await?;
            Ok(stored.map(|schedule| up(schedule, *offset)))
        })
    }

    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>> {
        Box::pin(async move {
            let guard = self.shift.offset_ms.read().await;
            let offset = *guard;
            let mut due = self.time(Cron, self.inner.scan_cron(request)).await?;
            due.now_unix_ms = due.now_unix_ms.saturating_add(offset);
            due.schedules = up_all(due.schedules, offset);
            Ok(due)
        })
    }

    fn advance_cron(
        &self,
        mut advance: CronAdvance,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let offset = self.shift.offset_ms.read().await;
            advance.scheduled_unix_ms = advance.scheduled_unix_ms.saturating_sub(*offset);
            advance.next_due_unix_ms = advance
                .next_due_unix_ms
                .map(|due| due.saturating_sub(*offset));
            self.time(Cron, self.inner.advance_cron(advance)).await
        })
    }

    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.time(
            Cron,
            self.inner.cancel_cron(id, incarnation, retention, actor),
        )
    }

    fn replace_cron(
        &self,
        mut schedule: CronAdmission,
        incarnation: [u8; 16],
        next_due_unix_ms: Option<i64>,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            let guard = self.shift.offset_ms.read().await;
            let offset = *guard;
            schedule.first_due_unix_ms = schedule.first_due_unix_ms.saturating_sub(offset);
            let cursor = next_due_unix_ms.map(|due| due.saturating_sub(offset));
            let replaced = self
                .time(Cron, self.inner.replace_cron(schedule, incarnation, cursor))
                .await?;
            Ok(replaced.map(|schedule| up(schedule, offset)))
        })
    }

    fn cron_occurrences(
        &self,
        mut query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>> {
        Box::pin(async move {
            let guard = self.shift.offset_ms.read().await;
            let offset = *guard;
            query.after = query.after.map(|after| occurrence_id(after, -offset));
            let page = self.time(Cron, self.inner.cron_occurrences(query)).await?;
            Ok(page
                .into_iter()
                .map(|occurrence| occurrence_up(occurrence, offset))
                .collect())
        })
    }

    fn list_cron(
        &self,
        request: CronList,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            let guard = self.shift.offset_ms.read().await;
            let offset = *guard;
            let page = self.time(Cron, self.inner.list_cron(request)).await?;
            Ok(up_all(page, offset))
        })
    }

    fn cron_catalog(
        &self,
        request: CronCatalog,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            let guard = self.shift.offset_ms.read().await;
            let offset = *guard;
            let page = self.time(Cron, self.inner.cron_catalog(request)).await?;
            Ok(up_all(page, offset))
        })
    }

    fn latest_cron_occurrence(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
    ) -> TaskFuture<'_, Result<Option<StoredCronOccurrence>, TaskStoreError>> {
        Box::pin(async move {
            let guard = self.shift.offset_ms.read().await;
            let offset = *guard;
            let latest = self
                .time(Cron, self.inner.latest_cron_occurrence(id, incarnation))
                .await?;
            Ok(latest.map(|occurrence| occurrence_up(occurrence, offset)))
        })
    }
}

impl DurableRuntime {
    /// 设置时钟偏移为 `offset_ms` 并循环执行 Cron tick 直至到期计划游标稳定，使补跑、跳过与 `Wait` 均按模板策略落库。
    pub(crate) async fn follow_cron_clock(
        &self,
        offset_ms: i64,
        shared: &Arc<RuntimeShared>,
        registry: &Arc<Registry>,
    ) -> Result<(), TaskStoreError> {
        self.cron_shift.set(offset_ms).await?;
        let declarations = registry.stored_declarations(None);
        if declarations.is_empty() {
            return Ok(());
        }
        let skipped = Arc::new(super::cron::Skipped::default());
        let mut previous = None;
        loop {
            let tick = super::cron::tick(
                self.store.clone(),
                shared.clone(),
                registry.clone(),
                self.signals.clone(),
                skipped.clone(),
            );
            tick.await?;
            let scan = CronScan {
                declarations: declarations.clone(),
                limit: shared.settings.cron_scan_limit,
                excluded: Vec::new(),
            };
            let due = self.store.scan_cron(scan).await?;
            let cursors: Vec<_> = due
                .schedules
                .iter()
                .map(|schedule| (schedule.admission.id, schedule.next_due_unix_ms))
                .collect();
            if cursors.is_empty() || previous.as_ref() == Some(&cursors) {
                return Ok(());
            }
            previous = Some(cursors);
        }
    }
}
