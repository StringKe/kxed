use super::*;

/// 交接测试辅助函数：将 `SystemTime` 换算为毫秒级 Unix 时间戳。
fn millis_of(time: SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// 累计交接超出 seen 窗口上限时淘汰最早条目，游标已推进至最新位置，接任节点仅触发后续 occurrence。
#[tokio::test]
async fn an_owner_taking_over_more_occurrences_than_the_seen_window_fires_none_of_them_again() {
    let registry = crate::task::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let runner = registry.runner::<InsertProbe>().unwrap();
    let runtime = CronRuntime::new(2, 4, 4_096);
    let record = fresh_record(runtime.insert(new_record(&runtime, &runner).await));
    let first = record.state.lock().unwrap().next_system.unwrap();
    let instant = |index: usize| first + std::time::Duration::from_secs(index as u64);
    let fired: Vec<_> = (0..12)
        .map(|index| CronOccurrenceId::new(record.id, millis_of(instant(index))))
        .collect();

    for (revision, from, to) in [(8, 0, 8), (12, 4, 12)] {
        let reply = record.apply_seen_handoff(
            record.incarnation(),
            revision,
            millis_of(instant(to)),
            &fired[from..to],
        );
        assert_eq!(reply, SeenHandoffReply::Applied);
    }
    let kept = record.state.lock().unwrap().seen.clone();
    assert_eq!(kept.len(), SEEN_LIMIT);
    assert!(fired[..4].iter().all(|id| !kept.contains(id)));

    let (settings, metrics) = (crate::task::TaskSettings::default(), Default::default());
    let mut now = record.due().expect("the handed-over cursor is scheduled");
    let mut produced = Vec::new();
    for _ in 0..3 {
        let mut handoffs = Vec::new();
        let placement = crate::task::LocalCronPlacement;
        for pending in
            runtime.take_due_owned(now, &placement, &settings, &metrics, &mut handoffs, 4)
        {
            assert!(pending.scheduled >= instant(12), "{:?}", pending.scheduled);
            pending.record.skip_admission(pending.scheduled);
            produced.push(pending.occurrence_id);
        }
        now += std::time::Duration::from_secs(1);
    }
    assert_eq!(produced.len(), 3);
    assert_eq!(
        produced[0],
        CronOccurrenceId::new(record.id, millis_of(instant(12)))
    );
    assert!(produced.iter().all(|id| !fired.contains(id)));
}

/// `handoff_snapshot` 原样导出当前 `revision` 与 `seen`，并将游标换算为毫秒级 Unix 时间戳。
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

/// 交接仅在同一代次内生效，防止低代次的已触发窗口覆盖新代次的首轮触发。
#[test]
fn apply_seen_handoff_rejects_another_incarnation() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);

    let reply = record.apply_seen_handoff(1, 9, millis_of(scheduled), &[]);

    assert_eq!(reply, SeenHandoffReply::Stale);
    assert_eq!(record.state.lock().unwrap().applied_revision, 0);
}

/// `revision` 不高于本地已应用水位的交接返回 `Stale`，保持本地游标与已触发窗口不变。
#[test]
fn apply_seen_handoff_rejects_a_revision_that_is_not_higher_than_applied() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);
    record.state.lock().unwrap().applied_revision = 5;
    let far_future_ms = millis_of(scheduled + std::time::Duration::from_secs(3_600));

    let reply = record.apply_seen_handoff(0, 5, far_future_ms, &[]);

    assert_eq!(reply, SeenHandoffReply::Stale);
    let state = record.state.lock().unwrap();
    assert_eq!(state.next_system, Some(scheduled), "cursor must not move");
    assert_eq!(state.applied_revision, 5);
}

/// 游标单调递增：即使交接 `revision` 更新，早于本地 `next_system` 的游标也不得回退本地进度。
#[test]
fn apply_seen_handoff_never_moves_the_cursor_backward() {
    let scheduled = SystemTime::now() + std::time::Duration::from_secs(3_600);
    let record = idle_record(scheduled, Instant::now(), &[]);
    let earlier_ms = millis_of(scheduled - std::time::Duration::from_secs(60));

    let reply = record.apply_seen_handoff(0, 1, earlier_ms, &[]);

    assert_eq!(reply, SeenHandoffReply::Applied);
    let state = record.state.lock().unwrap();
    assert_eq!(
        state.next_system,
        Some(scheduled),
        "an earlier snapshot cursor must never roll the local cursor back"
    );
}

/// 合并后的已触发窗口最多保留最新 8 条记录，较早的触发记录按序淘汰。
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

/// 已失活的记录拒绝接收交接并返回 `Unknown`。
#[test]
fn apply_seen_handoff_on_an_inactive_record_reports_unknown() {
    let scheduled = SystemTime::now();
    let record = idle_record(scheduled, Instant::now(), &[]);
    record.state.lock().unwrap().active = false;

    let reply = record.apply_seen_handoff(0, 1, millis_of(scheduled), &[]);

    assert_eq!(reply, SeenHandoffReply::Unknown);
}

/// 已应用的交接 `revision` 并入本地 `revision`，保证接任者后续发出的交接不会被下一任判为 `Stale`。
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
    let registry = crate::task::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let occurrence_id = CronOccurrenceId::new(record.id, millis_of(scheduled));
    let pending = CronPending {
        record: record.clone(),
        occurrence_id,
        scheduled,
        payload: Bytes::new(),
        runner: registry.runner::<InsertProbe>().unwrap(),
        options: crate::task::TaskOptions::default().with_max_result(64),
    };
    record.state.lock().unwrap().admitting = true;

    let task_id = crate::task::cron::schedule_id::occurrence_task_id(occurrence_id);
    assert!(record.commit(&pending, task_id));
    assert_eq!(record.handoff_snapshot().unwrap().revision, u64::MAX);
}

/// 两名前任先后向同一接任者交接时，携带更高组合 `revision` 的第二次交接正常应用。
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
