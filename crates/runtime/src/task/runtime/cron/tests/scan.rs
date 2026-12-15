use super::*;
use crate::task::metrics::TaskMetrics;
use crate::task::{
    CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement, TaskSettings,
};
use std::time::Duration;

const PLACEMENT_DEFERRAL: Duration = Duration::from_secs(60);
const BACKLOG: Duration = Duration::from_secs(5);

/// 最早 due 的缓存必须跟随 schedule 集合与 record 状态的每一次写入，缓存命中时结果不变。
#[tokio::test]
async fn the_earliest_due_tracks_every_write_to_a_schedule() {
    let registry = crate::task::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let runner = registry.runner::<InsertProbe>().unwrap();
    let runtime = CronRuntime::new(2, 4, 4_096);
    assert_eq!(runtime.next_due(), None);

    let record = fresh_record(runtime.insert(new_record(&runtime, &runner).await));
    let first = runtime.next_due();
    assert!(first.is_some());
    assert_eq!(runtime.next_due(), first);

    let later = Instant::now() + PLACEMENT_DEFERRAL;
    record.defer_for_placement(later);
    assert!(runtime.next_due().is_some_and(|due| due >= later));

    assert_eq!(runtime.mark_all_suspect(), 1);
    assert_eq!(runtime.next_due(), None);

    runtime.cancel(&record);
    assert_eq!(runtime.next_due(), None);
    assert_eq!(runtime.active_schedules(), 0);
}

struct Fixed(CronOwnership);

impl CronPlacement for Fixed {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        self.0
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }
}

/// 每秒一次的计划落后 `BACKLOG` 后跑一轮，返回产出的 occurrence 数与指标文本。
async fn round_after_a_backlog(
    ownership: CronOwnership,
    settings: TaskSettings,
) -> (usize, String) {
    let registry = crate::task::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let runner = registry.runner::<InsertProbe>().unwrap();
    let runtime = CronRuntime::new(2, 4, 4_096);
    let _record = fresh_record(runtime.insert(new_record(&runtime, &runner).await));
    let now = runtime.next_due().expect("a fresh schedule is due") + BACKLOG;
    let metrics = TaskMetrics::default();
    let mut handoffs = Vec::new();
    let pendings = runtime.take_due_owned(
        now,
        &Fixed(ownership),
        &settings,
        &metrics,
        &mut handoffs,
        4,
    );
    (pendings.len(), metrics.render(Default::default()))
}

const ONE_SKIPPED: &str = "kxed_task_cron_occurrence_total{outcome=\"skipped\"} 1\n";

/// owner 合并积压后触发最后一个，被合并的更早 occurrence 计一次 `skipped`。
#[tokio::test]
async fn the_owner_counts_a_merged_backlog_once() {
    let (pendings, metrics) =
        round_after_a_backlog(CronOwnership::Owned, TaskSettings::default()).await;
    assert_eq!(pendings, 1);
    assert!(metrics.contains(ONE_SKIPPED), "{metrics}");
}

/// 非 owner 与关掉调度的进程合并积压再越过合并后的 occurrence，同一轮也只计一次 `skipped`。
#[tokio::test]
async fn a_non_owner_counts_a_merged_and_passed_backlog_once() {
    let disabled = TaskSettings {
        scheduling_enabled: false,
        ..TaskSettings::default()
    };
    for (ownership, settings) in [
        (CronOwnership::Foreign, TaskSettings::default()),
        (CronOwnership::Owned, disabled),
    ] {
        let (pendings, metrics) = round_after_a_backlog(ownership, settings).await;
        assert_eq!(pendings, 0, "{ownership:?}");
        assert!(metrics.contains(ONE_SKIPPED), "{ownership:?}: {metrics}");
    }
}

#[tokio::test]
async fn paused_schedule_is_hidden_from_due_scan_until_resumed() {
    let registry = crate::task::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let runner = registry.runner::<InsertProbe>().unwrap();
    let runtime = CronRuntime::new(2, 4, 4_096);
    let record = fresh_record(runtime.insert(new_record(&runtime, &runner).await));
    let due = runtime.next_due().expect("fresh schedule has next_due");

    let paused = std::collections::HashSet::from([record.id]);
    assert!(runtime.apply_paused(&paused));
    assert!(!runtime.apply_paused(&paused));
    assert!(runtime.is_paused(record.id));
    assert_eq!(runtime.next_due(), None);

    let metrics = TaskMetrics::default();
    let mut handoffs = Vec::new();
    let pendings = runtime.take_due_owned(
        due + BACKLOG,
        &Fixed(CronOwnership::Owned),
        &TaskSettings::default(),
        &metrics,
        &mut handoffs,
        4,
    );
    assert!(pendings.is_empty());

    assert!(runtime.apply_paused(&std::collections::HashSet::new()));
    assert!(!runtime.is_paused(record.id));
    assert_eq!(runtime.next_due(), Some(due));
}
