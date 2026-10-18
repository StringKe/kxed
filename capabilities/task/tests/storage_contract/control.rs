use super::Store;
use crate::service_support::{until_async, UNTESTED_LEASE};
use kxed_task::storage::{ControlKind, ControlRow, TaskStoreError, MAINTENANCE_ROW};
use std::time::Duration;

fn pause(queue: &str) -> ControlRow {
    ControlRow::new(ControlKind::QueuePause, queue).with_state(1)
}

/// 按 (kind, name) 排序后的行内容，不含到期时刻。
async fn rows(store: &Store) -> Vec<(ControlKind, String, i64, String)> {
    let mut rows = store.control_rows().await.unwrap();
    rows.sort_by(|left, right| (left.kind, &left.name).cmp(&(right.kind, &right.name)));
    rows.into_iter()
        .map(|row| (row.kind, row.name, row.state, row.payload))
        .collect()
}

async fn names(store: &Store) -> Vec<String> {
    rows(store)
        .await
        .into_iter()
        .map(|(_, name, ..)| name)
        .collect()
}

/// 一条连接写入的控制行另一条连接读得到；同一 (kind, name) 再写是覆盖，删除后两边都读不到，删除不存在的行不报错。
pub async fn control_rows_are_shared_overwritten_and_deleted(store: Store, other: Store) {
    assert!(other.control_rows().await.unwrap().is_empty());
    let limit = |state| ControlRow::new(ControlKind::QueueConcurrency, "reports").with_state(state);
    let down = ControlRow::new(ControlKind::Maintenance, MAINTENANCE_ROW).with_payload("00ff");
    store.put_control(pause("reports"), None).await.unwrap();
    store.put_control(limit(4), None).await.unwrap();
    other.put_control(down, None).await.unwrap();
    let row =
        |kind, name: &str, state, payload: &str| (kind, name.to_owned(), state, payload.to_owned());
    let paused = row(ControlKind::QueuePause, "reports", 1, "");
    let maintenance = row(ControlKind::Maintenance, MAINTENANCE_ROW, 0, "00ff");
    let limited = |state| row(ControlKind::QueueConcurrency, "reports", state, "");
    assert_eq!(
        rows(&other).await,
        [paused, limited(4), maintenance.clone()]
    );
    other.put_control(limit(2), None).await.unwrap();
    let pause_kind = ControlKind::QueuePause;
    for _ in 0..2 {
        let delete = store.delete_control(pause_kind, "reports".to_owned());
        delete.await.unwrap();
    }
    assert_eq!(rows(&store).await, [limited(2), maintenance]);
    let unexpiring = other.control_rows().await.unwrap();
    assert!(unexpiring.iter().all(|row| row.until_unix_millis == 0));
}

/// 带期限的行按存储时钟到期后不再读到，没有期限的行留着；到期的行可以重新写入。
pub async fn an_expiring_control_row_ends_on_the_store_clock(store: Store, other: Store) {
    store.put_control(pause("mail"), None).await.unwrap();
    let hour = Some(UNTESTED_LEASE);
    store.put_control(pause("reports"), hour).await.unwrap();
    let now = other.clock().await.unwrap();
    let listed = other.control_rows().await.unwrap();
    let reports = listed.iter().find(|row| row.name == "reports").unwrap();
    assert!(reports.until_unix_millis > now, "{reports:?} at {now}");
    let shortest = Some(Duration::from_millis(1));
    store.put_control(pause("reports"), shortest).await.unwrap();
    until_async(async || names(&other).await == ["mail"]).await;
    other.put_control(pause("reports"), None).await.unwrap();
    assert_eq!(names(&store).await, ["mail", "reports"]);
    let listed = store.control_rows().await.unwrap();
    assert!(listed.iter().all(|row| row.until_unix_millis == 0));
}

/// 名字、状态或期限不合规的行在写入之前被拒绝。
pub async fn invalid_control_rows_are_rejected(store: Store, other: Store) {
    let invalid = [
        ControlRow::new(ControlKind::QueuePause, ""),
        pause("two words"),
        pause("reports").with_state(-1),
        pause("reports").with_payload("line\nbreak"),
    ];
    for row in invalid {
        assert_eq!(
            store.put_control(row, None).await,
            Err(TaskStoreError::InvalidRecord)
        );
    }
    let unbounded = Some(Duration::ZERO);
    assert_eq!(
        store.put_control(pause("reports"), unbounded).await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(other.control_rows().await.unwrap().is_empty());
}
