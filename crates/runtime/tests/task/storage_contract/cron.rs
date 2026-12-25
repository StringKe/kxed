use super::{RETENTION, Store, advance, declaration, occurrences, schedule, template};
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdmission, CronOccurrenceQuery, CronScan, StoredCronSchedule, TaskStoreError,
};

fn scan(excluded: Vec<(kxed_runtime::task::CronScheduleId, [u8; 16])>) -> CronScan {
    CronScan {
        declarations: vec![declaration()],
        limit: 1,
        excluded,
    }
}

pub async fn registration_is_idempotent_and_keeps_the_cursor(store: Store, other: Store) {
    let input = schedule(0);
    let (left, right) = tokio::join!(
        store.register_cron(input.clone()),
        other.register_cron(input.clone())
    );
    let (left, right) = (left.unwrap(), right.unwrap());
    assert_eq!(left.incarnation, right.incarnation);
    assert_eq!(left.admission.input, input.input);
    assert!(
        store
            .advance_cron(advance(&left, Some(1_000)))
            .await
            .unwrap()
    );
    let repeated = CronAdmission {
        first_due_unix_ms: 50_000,
        ..input.clone()
    };
    let again = other.register_cron(repeated).await.unwrap();
    assert_eq!(again.incarnation, left.incarnation);
    assert_eq!(again.next_due_unix_ms, Some(1_000));
    assert!(matches!(
        other
            .register_cron(template(&input, b"different template"))
            .await,
        Err(TaskStoreError::IdempotencyConflict)
    ));
}

pub async fn advance_commits_exactly_one_occurrence_and_task(store: Store, other: Store) {
    let record = store.register_cron(schedule(0)).await.unwrap();
    let due = other.scan_cron(scan(Vec::new())).await.unwrap();
    assert!(due.now_unix_ms > 0);
    assert_eq!(due.schedules.len(), 1);
    assert_eq!(due.schedules[0].admission.id, record.admission.id);
    let next = Some(due.now_unix_ms + 600_000);
    let (first, second) = (advance(&record, next), advance(&record, next));
    let (won_first, won_second) = tokio::join!(
        store.advance_cron(first.clone()),
        other.advance_cron(second.clone())
    );
    let won_first = won_first.unwrap();
    assert_ne!(won_first, won_second.unwrap());
    let (winner, loser) = if won_first {
        (&first.task, &second.task)
    } else {
        (&second.task, &first.task)
    };
    let stored = other.get(winner.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.input, winner.input);
    assert!(other.get(loser.id).await.unwrap().is_none());
    let recorded = other.cron_occurrences(occurrences(&record)).await.unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].task_id, winner.id);
    assert_eq!(recorded[0].id.scheduled_unix_ms(), 0);
    assert!(!store.advance_cron(first).await.unwrap());
    let current = other.get_cron(record.admission.id).await.unwrap().unwrap();
    assert_eq!(current.next_due_unix_ms, next);
    assert!(
        store
            .scan_cron(scan(Vec::new()))
            .await
            .unwrap()
            .schedules
            .is_empty()
    );
}

/// 未到期的游标不能被推进：到期判断属于存储时钟，调用方传入的计划时刻不能提前触发。
pub async fn advance_waits_for_the_store_clock(store: Store, other: Store) {
    let now = store.clock_unix_ms().await.unwrap();
    assert!(now > 0);
    let record = store.register_cron(schedule(now + 600_000)).await.unwrap();
    assert!(!other.advance_cron(advance(&record, None)).await.unwrap());
    assert!(
        other
            .scan_cron(scan(Vec::new()))
            .await
            .unwrap()
            .schedules
            .is_empty()
    );
    assert!(
        other
            .cron_occurrences(occurrences(&record))
            .await
            .unwrap()
            .is_empty()
    );
    let kept = store.get_cron(record.admission.id).await.unwrap().unwrap();
    assert_eq!(kept.next_due_unix_ms, Some(now + 600_000));
}

/// occurrence 的 task id 已被占用是确定的身份冲突：整次推进不落地，占用者原样保留，换一个 id 后同一游标仍可推进。
pub async fn advance_rejects_an_occupied_task_id_without_writing(store: Store, other: Store) {
    let record = store.register_cron(schedule(0)).await.unwrap();
    let request = advance(&record, Some(1_000));
    let mut occupant = request.task.clone();
    occupant.input = "occupant".into();
    occupant.fingerprint = *blake3::hash(b"occupant").as_bytes();
    store.admit(occupant.clone()).await.unwrap();
    assert_eq!(
        other.advance_cron(request).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    let kept = store.get_cron(record.admission.id).await.unwrap().unwrap();
    assert_eq!(kept.incarnation, record.incarnation);
    assert_eq!(kept.next_due_unix_ms, Some(0));
    assert!(
        other
            .cron_occurrences(occurrences(&record))
            .await
            .unwrap()
            .is_empty()
    );
    let stored = other.get(occupant.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.input, occupant.input);
    assert!(!stored.admission.scheduled);
    let retry = advance(&record, Some(1_000));
    assert!(store.advance_cron(retry.clone()).await.unwrap());
    let recorded = other.cron_occurrences(occurrences(&record)).await.unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].task_id, retry.task.id);
}

pub async fn cancel_fences_the_old_incarnation_and_keeps_its_history(store: Store, other: Store) {
    let input = schedule(0);
    let old = store.register_cron(input.clone()).await.unwrap();
    assert!(
        store
            .advance_cron(advance(&old, Some(1_000)))
            .await
            .unwrap()
    );
    let advanced = store.get_cron(input.id).await.unwrap().unwrap();
    assert!(
        store
            .cancel_cron(input.id, old.incarnation, RETENTION, Actor::system())
            .await
            .unwrap()
    );
    let rebuilt = other.register_cron(input.clone()).await.unwrap();
    assert_ne!(rebuilt.incarnation, old.incarnation);
    assert!(!rebuilt.cancelled);
    assert!(
        !store
            .advance_cron(advance(&advanced, Some(2_000)))
            .await
            .unwrap()
    );
    assert!(
        !store
            .cancel_cron(input.id, old.incarnation, RETENTION, Actor::system())
            .await
            .unwrap()
    );
    assert_eq!(
        other
            .cron_occurrences(occurrences(&old))
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        store
            .advance_cron(advance(&rebuilt, Some(1_000)))
            .await
            .unwrap()
    );
    assert_eq!(
        other
            .cron_occurrences(occurrences(&rebuilt))
            .await
            .unwrap()
            .len(),
        1
    );
}

/// 以游标为条件的替换在 advance 推进游标之后落空，记录保持原代次；按当前游标替换直接开启新代次，不经过已取消状态。
pub async fn replace_is_conditioned_on_the_cursor(store: Store, other: Store) {
    let record = store.register_cron(schedule(0)).await.unwrap();
    let (id, incarnation) = (record.admission.id, record.incarnation);
    assert!(
        store
            .advance_cron(advance(&record, Some(1_000)))
            .await
            .unwrap()
    );
    let replacement = CronAdmission {
        first_due_unix_ms: 1_000,
        ..template(&record.admission, b"replacement template")
    };
    assert!(
        store
            .replace_cron(replacement.clone(), incarnation, Some(0))
            .await
            .unwrap()
            .is_none()
    );
    let kept = store.get_cron(id).await.unwrap().unwrap();
    assert_eq!(kept.incarnation, incarnation);
    assert_eq!(kept.admission.input, record.admission.input);
    let current = store
        .replace_cron(replacement.clone(), incarnation, Some(1_000))
        .await
        .unwrap()
        .unwrap();
    assert_ne!(current.incarnation, incarnation);
    assert!(!current.cancelled);
    assert_eq!(current.next_due_unix_ms, Some(1_000));
    let stored = other.get_cron(id).await.unwrap().unwrap();
    assert_eq!(stored.incarnation, current.incarnation);
    assert_eq!(stored.admission.input, replacement.input);
    assert!(
        store
            .replace_cron(replacement, incarnation, Some(1_000))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !store
            .advance_cron(advance(&kept, Some(2_000)))
            .await
            .unwrap()
    );
}

/// 已取消记录的重建开启新代次并允许写入新模板；活动记录的模板不可替换。
pub async fn rebuilding_a_cancelled_schedule_replaces_its_template(store: Store, other: Store) {
    let input = schedule(0);
    let old = store.register_cron(input.clone()).await.unwrap();
    assert!(
        store
            .cancel_cron(input.id, old.incarnation, RETENTION, Actor::system())
            .await
            .unwrap()
    );
    let replaced = template(&input, b"replacement template");
    let rebuilt = store.register_cron(replaced.clone()).await.unwrap();
    assert_ne!(rebuilt.incarnation, old.incarnation);
    assert!(!rebuilt.cancelled);
    let stored = other.get_cron(replaced.id).await.unwrap().unwrap();
    assert_eq!(stored.incarnation, rebuilt.incarnation);
    assert_eq!(stored.admission.input, replaced.input);
    assert_eq!(stored.admission.fingerprint, replaced.fingerprint);
    assert!(matches!(
        other.register_cron(input).await,
        Err(TaskStoreError::IdempotencyConflict)
    ));
}

/// 被排除的代次不占扫描页，同 id 的其他代次不受影响。
pub async fn scan_skips_excluded_incarnations_without_shrinking_the_page(
    store: Store,
    other: Store,
) {
    let mut registered = Vec::new();
    for due in 0..3 {
        registered.push(store.register_cron(schedule(due)).await.unwrap());
    }
    let key = |record: &StoredCronSchedule| (record.admission.id, record.incarnation);
    let page = other
        .scan_cron(scan(vec![key(&registered[0]), key(&registered[1])]))
        .await
        .unwrap();
    assert_eq!(page.schedules.len(), 1);
    assert_eq!(page.schedules[0].admission.id, registered[2].admission.id);
    let stale = (registered[0].admission.id, [0; 16]);
    let page = other.scan_cron(scan(vec![stale])).await.unwrap();
    assert_eq!(page.schedules.len(), 1);
    assert_eq!(page.schedules[0].admission.id, registered[0].admission.id);
}

pub async fn occurrence_pages_follow_the_scheduled_cursor(store: Store, other: Store) {
    let mut record = store.register_cron(schedule(0)).await.unwrap();
    let mut tasks = Vec::new();
    for next in 1..=5 {
        let request = advance(&record, Some(next));
        tasks.push(request.task.id);
        assert!(store.advance_cron(request).await.unwrap());
        record = store.get_cron(record.admission.id).await.unwrap().unwrap();
    }
    let mut query = CronOccurrenceQuery {
        limit: 2,
        ..occurrences(&record)
    };
    let mut seen = Vec::new();
    loop {
        let page = other.cron_occurrences(query).await.unwrap();
        assert!(page.len() <= 2);
        let Some(last) = page.last() else { break };
        query.after = Some(last.id);
        seen.extend(
            page.iter()
                .map(|item| (item.id.scheduled_unix_ms(), item.task_id)),
        );
    }
    assert_eq!(seen, (0..5).zip(tasks).collect::<Vec<_>>());
}
