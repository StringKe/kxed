use super::*;

/// handoff 测试专用：把 `SystemTime` 换算成 wire 上的 unix millis，独立于
/// `record.rs` 里同名的私有实现，避免为测试放宽生产代码的可见性。
fn millis_of(time: SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// `handoff_snapshot` 只是一次只读投影：`revision` 与 `seen` 原样带出，
/// cursor 换算成 wire 上的 unix millis。
#[test]
fn handoff_snapshot_carries_the_current_revision_cursor_and_seen() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);
    let occurrence_id = CronOccurrenceId::new(record.id, 1_700_000_000_000);
    {
        let mut state = record.state.lock().unwrap();
        state.revision = 3;
        state.seen.push_back(occurrence_id);
    }

    let intent = record.handoff_snapshot().expect("record is active");

    assert_eq!(intent.schedule_id, record.id);
    assert_eq!(intent.revision, 3);
    assert_eq!(intent.seen, vec![occurrence_id]);
    assert_eq!(intent.incarnation, 0);
}

/// 交接只在同一代次之间有意义：同内容重建复用同一个 id，跨代 handoff 会把
/// 上一代的 seen window 盖到新一代身上，抹掉它的第一次触发。
#[test]
fn apply_seen_handoff_rejects_another_incarnation() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);

    let reply = record.apply_seen_handoff(1, 9, millis_of(scheduled), &[]);

    assert_eq!(reply, SeenHandoffReply::Stale);
    assert_eq!(record.state.lock().unwrap().applied_revision, 0);
}

/// `revision` 不高于本地已应用版本的 handoff 必须回 `Stale`，且完全不改
/// cursor 或 seen——防止乱序或重复到达的 late 交接覆盖更新的状态。
#[test]
fn apply_seen_handoff_rejects_a_revision_that_is_not_higher_than_applied() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);
    record.state.lock().unwrap().applied_revision = 5;
    let far_future_millis = millis_of(scheduled + std::time::Duration::from_secs(3_600));

    let reply = record.apply_seen_handoff(0, 5, far_future_millis, &[]);

    assert_eq!(reply, SeenHandoffReply::Stale);
    let state = record.state.lock().unwrap();
    assert_eq!(state.next_system, Some(scheduled), "cursor must not move");
    assert_eq!(state.applied_revision, 5);
}

/// cursor 只前进：快照携带的 cursor 早于本地 `next_system` 时，本地必须
/// 保持不变，即便 `revision` 本身是更新的。
#[test]
fn apply_seen_handoff_never_moves_the_cursor_backward() {
    let scheduled = SystemTime::now() + std::time::Duration::from_secs(3_600);
    let record = idle_record(scheduled, Instant::now(), &[]);
    let earlier_millis = millis_of(scheduled - std::time::Duration::from_secs(60));

    let reply = record.apply_seen_handoff(0, 1, earlier_millis, &[]);

    assert_eq!(reply, SeenHandoffReply::Applied);
    let state = record.state.lock().unwrap();
    assert_eq!(
        state.next_system,
        Some(scheduled),
        "an earlier snapshot cursor must never roll the local cursor back"
    );
}

/// 合并后的 seen 只保留最新 8 条，旧到期的 occurrence 被挤出窗口。
#[test]
fn apply_seen_handoff_merges_seen_and_keeps_only_the_newest_eight() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);
    let incoming: Vec<CronOccurrenceId> = (0..10)
        .map(|index| CronOccurrenceId::new(record.id, 1_700_000_000_000 + index))
        .collect();

    let reply = record.apply_seen_handoff(0, 1, millis_of(scheduled), &incoming);

    assert_eq!(reply, SeenHandoffReply::Applied);
    let state = record.state.lock().unwrap();
    assert_eq!(state.seen.len(), SEEN_LIMIT);
    assert_eq!(
        state.seen.iter().copied().collect::<Vec<_>>(),
        incoming[incoming.len() - SEEN_LIMIT..]
    );
}

/// 已取消（不再 `active`）的 record 没有状态可以接手，handoff 必须回
/// `Unknown` 且不复活任何调度状态。
#[test]
fn apply_seen_handoff_on_an_inactive_record_reports_unknown() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);
    record.state.lock().unwrap().active = false;

    let reply = record.apply_seen_handoff(0, 1, millis_of(scheduled), &[]);

    assert_eq!(reply, SeenHandoffReply::Unknown);
}

/// 接过来的 revision 必须并进本地 revision：否则接任者自己发出的交接会因为
/// 数值偏小被下一任判成 Stale，整份 seen 与 cursor 被丢弃。
#[test]
fn an_applied_revision_is_folded_into_the_outgoing_revision() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);

    let reply = record.apply_seen_handoff(0, 10, millis_of(scheduled), &[]);

    assert_eq!(reply, SeenHandoffReply::Applied);
    assert_eq!(
        record.handoff_snapshot().unwrap().revision,
        10,
        "本机后续发出的交接必须携带并进后的 revision"
    );
}

/// 对端交接来的 revision 已到 u64 上限时，本机下一次 commit 不能溢出。
#[test]
fn a_commit_after_a_maximal_handoff_revision_saturates() {
    let scheduled = SystemTime::now();
    let record = Arc::new(idle_record(scheduled, Instant::now(), &[]));
    assert_eq!(
        record.apply_seen_handoff(0, u64::MAX, millis_of(scheduled), &[]),
        SeenHandoffReply::Applied
    );
    let registry = crate::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let occurrence_id = CronOccurrenceId::new(record.id, millis_of(scheduled));
    let pending = CronPending {
        record: record.clone(),
        occurrence_id,
        scheduled,
        payload: Bytes::new(),
        runner: registry.runner::<InsertProbe>().unwrap(),
        options: crate::TaskOptions::default().with_max_result(64),
    };
    record.state.lock().unwrap().admitting = true;

    let task_id = crate::cron::schedule_id::occurrence_task_id(occurrence_id);
    assert!(record.commit(&pending, task_id));
    assert_eq!(record.handoff_snapshot().unwrap().revision, u64::MAX);
}

/// 两个不同前任先后交接给同一个接任者：第二次交接携带的 revision 是「自己的
/// commit 次数与已应用 revision 的上确界」，不能被判成 Stale 整体丢弃。
#[test]
fn a_second_predecessor_handoff_is_not_rejected_as_stale() {
    let scheduled = SystemTime::now();
    let predecessor = idle_record(scheduled, Instant::now(), &[]);
    assert_eq!(
        predecessor.apply_seen_handoff(0, 10, millis_of(scheduled), &[]),
        SeenHandoffReply::Applied
    );
    let forwarded = predecessor.handoff_snapshot().unwrap().revision;

    let receiver = idle_record(scheduled, Instant::now(), &[]);
    assert_eq!(
        receiver.apply_seen_handoff(0, 10, millis_of(scheduled), &[]),
        SeenHandoffReply::Applied
    );

    assert_eq!(
        receiver.apply_seen_handoff(0, forwarded + 1, millis_of(scheduled), &[]),
        SeenHandoffReply::Applied,
        "来自另一个前任的更高 revision 不得被整体丢弃"
    );
}
