use super::{Store, advance, occurrences, schedule};

/// 跳过积压只移动游标：不接纳任务、不写 occurrence，持先前游标的推进随后按条件比较落空；无后续触发点时计划耗尽而非取消。
pub async fn a_skipping_advance_moves_only_the_cursor(store: Store, other: Store) {
    let record = store.register_cron(schedule(0)).await.unwrap();
    let id = record.admission.id;
    let mut skip = advance(&record, Some(5_000));
    skip.admit = false;
    assert!(other.advance_cron(skip.clone()).await.unwrap());
    assert!(store.get(skip.task.id).await.unwrap().is_none());
    assert!(
        other
            .cron_occurrences(occurrences(&record))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .latest_cron_occurrence(id, record.incarnation)
            .await
            .unwrap(),
        None
    );
    let moved = other.get_cron(id).await.unwrap().unwrap();
    assert_eq!(moved.next_due_unix_ms, Some(5_000));
    assert!(!store.advance_cron(skip).await.unwrap());

    let fire = advance(&moved, Some(9_000));
    assert!(store.advance_cron(fire.clone()).await.unwrap());
    let fired = other.get(fire.task.id).await.unwrap().unwrap();
    assert_eq!(fired.admission.input, fire.task.input);

    let current = store.get_cron(id).await.unwrap().unwrap();
    let mut end = advance(&current, None);
    end.admit = false;
    assert!(other.advance_cron(end.clone()).await.unwrap());
    assert!(store.get(end.task.id).await.unwrap().is_none());
    let exhausted = store.get_cron(id).await.unwrap().unwrap();
    assert_eq!(exhausted.next_due_unix_ms, None);
    assert!(!exhausted.cancelled);
    let recorded = other.cron_occurrences(occurrences(&record)).await.unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].task_id, fire.task.id);
}

/// overlap 判定读的是计划时刻最晚的一次 occurrence，两个连接看到同一条。
pub async fn the_latest_occurrence_is_the_most_recently_scheduled(store: Store, other: Store) {
    let record = store.register_cron(schedule(0)).await.unwrap();
    let id = record.admission.id;
    let mut fired = Vec::new();
    let mut current = record.clone();
    for next in [1_000, 2_000, 3_000] {
        let request = advance(&current, Some(next));
        assert!(store.advance_cron(request.clone()).await.unwrap());
        fired.push(request.task.id);
        current = store.get_cron(id).await.unwrap().unwrap();
    }
    for reader in [&store, &other] {
        let latest = reader
            .latest_cron_occurrence(id, record.incarnation)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest.task_id, fired[2]);
        assert_eq!(latest.id.scheduled_unix_ms(), 2_000);
    }
    assert_eq!(
        other.latest_cron_occurrence(id, [0; 16]).await.unwrap(),
        None,
        "another incarnation has no occurrences"
    );
}
