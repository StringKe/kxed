use kxed_task::storage::{lease_millis, retention_millis, CronOccurrenceQuery, TaskStoreError};
use kxed_task::{CronOccurrenceId, CronScheduleId};
use std::time::Duration;

/// 自定义 `TaskStore` 只依赖公开 API 就要能构造 occurrence id，并套用内置后端的租期与保留期规则。
#[test]
fn a_custom_store_builds_ids_and_duration_rules_from_the_public_api() {
    let schedule = CronScheduleId::from_bytes([7; 16]);
    let occurrence = CronOccurrenceId::new(schedule, 1_700_000_000_000);
    assert_eq!(occurrence.to_string().parse(), Ok(occurrence));
    let query = CronOccurrenceQuery {
        id: schedule,
        incarnation: [1; 16],
        after: Some(occurrence),
        limit: 1,
    };
    assert_eq!(query.validate(), Ok(()));

    assert_eq!(lease_millis(Duration::from_millis(1)), Ok(1));
    assert_eq!(
        lease_millis(Duration::from_secs(24 * 60 * 60)),
        Ok(86_400_000)
    );
    for rejected in [
        Duration::ZERO,
        Duration::from_micros(999),
        Duration::from_secs(24 * 60 * 60 + 1),
    ] {
        assert_eq!(lease_millis(rejected), Err(TaskStoreError::InvalidRecord));
    }
    assert_eq!(retention_millis(Duration::from_millis(1)), Ok(1));
    assert_eq!(
        retention_millis(Duration::from_micros(999)),
        Err(TaskStoreError::InvalidRecord)
    );
}
