use super::*;
use crate::cron::protocol::CronInsert;
use crate::TaskSpec as _;

mod duplicate;
mod fence;
mod handoff;
mod scan;

fn fresh_record(inserted: CronInsert) -> Arc<CronRecord> {
    match inserted {
        CronInsert::Fresh(record) => record,
        _ => panic!("expected a freshly inserted record"),
    }
}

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
        label: None,
        incarnation: AtomicU64::new(0),
        suspect: AtomicBool::new(false),
        revoked: AtomicBool::new(false),
        published: AtomicBool::new(true),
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
            retry_after: None,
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

/// 中断的 admission 必须释放临时占用，仍有效的记录才能继续后续调度。
#[test]
fn abandon_reopens_the_admitting_gate_and_makes_the_record_due_again() {
    let now = Instant::now();
    let record = deterministic_record(SystemTime::now(), now);
    assert_eq!(record.due(), None);

    record.abandon();

    assert_eq!(record.due(), Some(now));
}

/// `peek_owned` / `advance_without_seen` / `merge_backlog` 都要求 `!admitting`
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
fn merge_backlog_is_a_no_op_without_a_backlog() {
    let scheduled = SystemTime::now();
    let due = Instant::now();
    let record = idle_record(scheduled, due, &[]);

    // `due` 就是「现在」，只有一个到期 occurrence，没有可合并的积压。
    assert!(!record.merge_backlog(due));
    let state = record.state.lock().unwrap();
    assert_eq!(state.next_system, Some(scheduled));
    assert_eq!(state.next_due, Some(due));
}

#[test]
fn merge_backlog_moves_the_cursor_to_the_latest_due_occurrence() {
    let scheduled = SystemTime::now();
    let due = Instant::now();
    let record = idle_record(scheduled, due, &[]);
    // schedule 每秒触发一次，5 秒的积压合并成不晚于 `now` 的最后一个。
    let backlog = std::time::Duration::from_secs(5);
    let now = due + backlog;

    assert!(record.merge_backlog(now));

    let state = record.state.lock().unwrap();
    let latest = state.next_system.unwrap();
    assert!(latest > scheduled + std::time::Duration::from_secs(3));
    assert!(
        latest <= scheduled + backlog,
        "合并后的 occurrence 不能晚于当前时刻"
    );
    let next_due = state.next_due.unwrap();
    assert!(
        next_due > due && next_due <= now,
        "合并后的 occurrence 必须立即到期"
    );
}

/// 容量类瞬时失败必须保住 cursor：SPEC 7.5 要求容量满时 cursor 停在最后一个
/// accepted 或 Seen occurrence，推进 cursor 等于静默丢一次执行。
#[test]
fn hold_for_capacity_keeps_the_cursor_and_backs_off() {
    let scheduled = SystemTime::now();
    let due = Instant::now();
    let record = deterministic_record(scheduled, due);

    record.hold_for_capacity(scheduled, due);

    let state = record.state.lock().unwrap();
    assert!(state.active, "capacity pressure must not kill the schedule");
    assert!(!state.admitting, "the admitting gate must be released");
    assert_eq!(
        state.next_system,
        Some(scheduled),
        "cursor must stay on the deferred occurrence"
    );
    assert_eq!(state.next_due, Some(due));
    assert!(
        state.retry_after.is_some_and(|retry| retry > due),
        "the retry must be backed off instead of spinning"
    );
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct InsertProbe;

impl crate::TaskSpec for InsertProbe {
    type Output = ();
    type Error = String;
    const KEY: u64 = 45_101;
    const NAME: &'static str = "test.cron-insert-probe";
    const VERSION: u32 = 1;
    const MODE: crate::TaskMode = crate::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl crate::NormalTask for InsertProbe {
    async fn run(self, _context: &crate::TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

async fn new_record(
    runtime: &CronRuntime,
    runner: &Arc<dyn crate::registry::ErasedRunner>,
) -> NewCronRecord {
    let (slot, payload_lease) = runtime.acquire_schedule(1).await.unwrap();
    let schedule = crate::CronSchedule::parse("* * * * * * *")
        .unwrap()
        .compiled();
    let (next_system, next_due) = initial_occurrence(&schedule).unwrap();
    NewCronRecord {
        id: CronScheduleId::from_bytes([5; 16]),
        kind: InsertProbe::KEY,
        identity: "test.cron-insert-probe",
        version: 1,
        type_id: TypeId::of::<InsertProbe>(),
        expression: Arc::from("* * * * * * *"),
        label: None,
        schedule,
        next_system,
        next_due,
        payload: Bytes::from_static(b"x"),
        runner: runner.clone(),
        options: crate::TaskOptions::default().with_max_result(64),
        slot,
        payload_lease,
        incarnation: None,
    }
}

/// 对端取消把这条 id 推到 u64 上限后，本机重建没有更高代次可用，只能按已取消收口。
#[tokio::test]
async fn insert_after_a_maximal_cancelled_incarnation_reports_cancelled() {
    let registry = crate::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let runner = registry.runner::<InsertProbe>().unwrap();
    let runtime = CronRuntime::new(2, 4, 4_096);
    let metrics = crate::metrics::TaskMetrics::default();
    runtime.apply_cancel(CronScheduleId::from_bytes([5; 16]), u64::MAX, &metrics);

    let inserted = runtime.insert(new_record(&runtime, &runner).await);

    assert!(matches!(inserted, CronInsert::Cancelled(u64::MAX)));
    assert_eq!(runtime.active_schedules(), 0);
}

/// 本机 `schedule_cron` 与入站 `accept_cron_admit` 会真正并行穿过 lookup 去重，
/// 因此同 id 守卫必须在 insert 的锁区间里：后到者拿到既有 record，输掉的那份
/// 连同它的 schedule slot 与 payload lease 一起归还。
#[tokio::test]
async fn insert_returns_the_existing_record_for_a_duplicate_id() {
    let registry = crate::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let runner = registry.runner::<InsertProbe>().unwrap();
    let runtime = CronRuntime::new(2, 4, 4_096);

    let first = fresh_record(runtime.insert(new_record(&runtime, &runner).await));
    let CronInsert::Present(second) = runtime.insert(new_record(&runtime, &runner).await) else {
        panic!("同 id 的第二次插入不是新建");
    };

    assert!(
        Arc::ptr_eq(&first, &second),
        "后到者必须拿到 map 里那条 record"
    );
    assert_eq!(runtime.active_schedules(), 1);
    assert!(
        runtime.acquire_schedule(1).await.is_some(),
        "输掉的那份必须归还 schedule slot"
    );
}
