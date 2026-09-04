use super::*;

/// 外部集成测试驱动真实 cron 触发依赖真实 `SystemTime`，无法确定性地区分
/// 「推进到下一个 due instant」与「原地重试同一个 occurrence」。这里直接构造
/// `CronRecordState` 验证 `skip_admission` / `reject_admission` 的状态迁移。
fn deterministic_record(next_system: SystemTime, next_due: Instant) -> CronRecord {
    CronRecord {
        id: CronScheduleId::from_bytes([0; 16]),
        kind: 1,
        identity: "test.cron.record",
        version: 1,
        type_id: TypeId::of::<()>(),
        expression: Arc::from("* * * * * * *"),
        cancelled: AtomicBool::new(false),
        cancel_notify: Notify::new(),
        last_ownership: AtomicU8::new(0),
        state: Mutex::new(CronRecordState {
            active: true,
            admitting: true,
            schedule: crate::CronSchedule::parse("* * * * * * *")
                .unwrap()
                .compiled(),
            next_system: Some(next_system),
            next_due: Some(next_due),
            placement_retry: None,
            template: None,
            seen: VecDeque::new(),
            occurrences: VecDeque::new(),
            revision: 0,
            applied_revision: 0,
        }),
    }
}

#[test]
fn skip_admission_advances_cursor_without_deactivating() {
    let scheduled = SystemTime::now();
    let due = Instant::now();
    let record = deterministic_record(scheduled, due);

    record.skip_admission(scheduled);

    let state = record.state.lock().unwrap();
    assert!(state.active, "transient failure must not kill the schedule");
    assert!(!state.admitting);
    assert_ne!(
        state.next_system,
        Some(scheduled),
        "cursor must move past the failed occurrence, not retry it"
    );
    assert_ne!(state.next_due, Some(due));
}

#[test]
fn reject_admission_deactivates_and_clears_cursor() {
    let scheduled = SystemTime::now();
    let due = Instant::now();
    let record = deterministic_record(scheduled, due);

    record.reject_admission();

    let state = record.state.lock().unwrap();
    assert!(!state.active, "permanent failure must kill the schedule");
    assert!(!state.admitting);
    assert_eq!(state.next_system, None);
    assert_eq!(state.next_due, None);
}

/// occurrence TaskId 已经登记过时这次 admission 只能作废。作废必须放开
/// `admitting` 门，否则 `due()` 永远返回 None，这条 schedule 从此不再触发。
#[test]
fn abandon_reopens_the_admitting_gate_and_makes_the_record_due_again() {
    let now = Instant::now();
    let record = deterministic_record(SystemTime::now(), now);
    assert_eq!(record.due(), None);

    record.abandon();

    assert_eq!(record.due(), Some(now));
}

/// `remove_stale` 只在当前槽位仍然持有同一个 `Arc` 时才腾出 id：一条从未插入过
/// `schedules` map 的 record 调用它必须是彻底的 no-op，不能误删别的槽位。
#[test]
fn remove_stale_is_a_no_op_when_the_record_was_never_inserted() {
    let now = SystemTime::now();
    let due = Instant::now();
    let runtime = CronRuntime::new(4, 4, 4_096);
    let never_inserted = Arc::new(deterministic_record(now, due));

    runtime.remove_stale(&never_inserted);

    assert!(runtime.lookup(never_inserted.id).is_none());
    assert_eq!(runtime.active_schedules(), 0);
}

/// `peek_owned` / `advance_without_seen` / `catch_up_skip` 都要求 `!admitting`
/// （它们服务 owner 判定路径，不消耗 `take_due` 的 admission 语义），单独给它们
/// 一个 idle（未在 admitting 中）的构造。
fn idle_record(
    next_system: SystemTime,
    next_due: Instant,
    seen: &[CronOccurrenceId],
) -> CronRecord {
    let mut record = deterministic_record(next_system, next_due);
    record.state.get_mut().unwrap().admitting = false;
    record.state.get_mut().unwrap().seen = seen.iter().copied().collect();
    record
}

/// handoff 测试专用：把 `SystemTime` 换算成 wire 上的 unix millis，独立于
/// `record.rs` 里同名的私有实现，避免为测试放宽生产代码的可见性。
fn millis_of(time: SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[test]
fn peek_owned_reports_scheduled_occurrence_and_seen_flag() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);

    let (peeked_scheduled, occurrence_id, seen) = record.peek_owned().unwrap();

    assert_eq!(peeked_scheduled, scheduled);
    assert!(
        !seen,
        "a fresh record must not report its own occurrence as seen"
    );
    assert_eq!(occurrence_id.schedule_id(), record.id);
}

#[test]
fn peek_owned_reports_seen_when_the_occurrence_id_is_already_recorded() {
    let scheduled = SystemTime::now();
    let probe = idle_record(scheduled, Instant::now(), &[]);
    let (_, occurrence_id, _) = probe.peek_owned().unwrap();
    let record = idle_record(scheduled, Instant::now(), &[occurrence_id]);

    let (_, _, seen) = record.peek_owned().unwrap();

    assert!(
        seen,
        "an occurrence already present in `seen` must be reported as seen"
    );
}

#[test]
fn advance_without_seen_moves_cursor_and_leaves_seen_untouched() {
    let scheduled = SystemTime::now();
    let due = Instant::now();
    let record = idle_record(scheduled, due, &[]);

    let advanced = record.advance_without_seen(scheduled);

    assert!(advanced);
    let state = record.state.lock().unwrap();
    assert_ne!(state.next_system, Some(scheduled));
    assert_ne!(state.next_due, Some(due));
    assert!(
        state.seen.is_empty(),
        "Foreign/seen-hit advancement must never write seen"
    );
}

#[test]
fn catch_up_skip_is_a_no_op_within_the_limit() {
    let scheduled = SystemTime::now();
    let due = Instant::now();
    let record = idle_record(scheduled, due, &[]);

    // `due` 就是「现在」，还没有任何积压，必须走正常的逐个处理路径。
    assert!(record.catch_up_skip(32, due).is_none());
    let state = record.state.lock().unwrap();
    assert_eq!(state.next_system, Some(scheduled));
    assert_eq!(state.next_due, Some(due));
}

#[test]
fn catch_up_skip_jumps_past_the_backlog_when_it_exceeds_the_limit() {
    let scheduled = SystemTime::now();
    let due = Instant::now();
    let record = idle_record(scheduled, due, &[]);
    // schedule 是每秒触发一次；5 秒的积压远超 `limit = 2`。
    let now = due + std::time::Duration::from_secs(5);

    let skipped = record
        .catch_up_skip(2, now)
        .expect("backlog exceeds the limit");

    assert!(skipped > 2, "must report more than the limit was skipped");
    let state = record.state.lock().unwrap();
    assert!(
        state.next_system.unwrap() > scheduled + std::time::Duration::from_secs(3),
        "must jump close to `now`, not replay the original backlog start"
    );
    assert!(state.next_due.unwrap() > due);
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
}

/// `revision` 不高于本地已应用版本的 handoff 必须回 `Stale`，且完全不改
/// cursor 或 seen——防止乱序或重复到达的 late 交接覆盖更新的状态。
#[test]
fn apply_seen_handoff_rejects_a_revision_that_is_not_higher_than_applied() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);
    record.state.lock().unwrap().applied_revision = 5;
    let far_future_millis = millis_of(scheduled + std::time::Duration::from_secs(3_600));

    let reply = record.apply_seen_handoff(5, far_future_millis, &[]);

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

    let reply = record.apply_seen_handoff(1, earlier_millis, &[]);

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

    let reply = record.apply_seen_handoff(1, millis_of(scheduled), &incoming);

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

    let reply = record.apply_seen_handoff(1, millis_of(scheduled), &[]);

    assert_eq!(reply, SeenHandoffReply::Unknown);
}
