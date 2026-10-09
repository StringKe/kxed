use super::*;
use std::time::Duration;

const PLACEMENT_DEFERRAL: Duration = Duration::from_secs(60);

/// 最早 due 的缓存必须跟随 schedule 集合与 record 状态的每一次写入，缓存命中时结果不变。
#[tokio::test]
async fn the_earliest_due_tracks_every_write_to_a_schedule() {
    let registry = crate::registry::Registry::default();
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
