use super::service_support::{Host, Probe, UNTESTED_LEASE, settings, until};
use super::support::{DatabaseFixture, UNTESTED_DEADLINE};
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::storage::{CronAdmission, CronAdvance, SqlTaskStore, TaskLease};
use kxed_runtime::task::{
    CancellationToken, TaskId, TaskOutcome, TaskService, TaskSettings, TaskStatus, TaskSubmitError,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize};
use std::time::Duration;

#[cfg(all(feature = "task-postgres", feature = "task-mysql"))]
mod blackhole_server;
#[cfg(all(feature = "task-postgres", feature = "task-mysql"))]
mod blackholed;
mod checkpoint;
mod claim_admission;
mod clock;
mod confirmation;
mod counters;
mod cron;
mod cron_claim;
mod cron_reconcile;
mod cron_store;
mod dispatcher;
mod dispatcher_exit;
mod drain;
mod finish_identity;
mod graph;
mod interrupted_claim;
mod isolation;
mod limits;
mod linked;
mod remote_observe;
mod renewal;
#[cfg(feature = "task-mysql")]
mod reply_sync;
mod results;
mod scheduling;
mod shutdown;
mod task_store;

pub(crate) struct FaultStore {
    inner: SqlTaskStore,
    lose_admission_reply: AtomicBool,
    hold_admission_reply: AtomicBool,
    drop_admission: AtomicBool,
    admitted: std::sync::Mutex<Option<TaskId>>,
    block_cancel: AtomicBool,
    corrupt_cancel: AtomicBool,
    lose_cancel_reply: AtomicBool,
    cancel_calls: AtomicUsize,
    block_finish: AtomicBool,
    pub(crate) finish_calls: AtomicUsize,
    lose_cron_registration_reply: AtomicBool,
    lose_cron_replace_reply: AtomicBool,
    fail_cron_clock: AtomicBool,
    lag_cron_clock_ms: AtomicI64,
    fail_clock_after_cron_replace: AtomicBool,
    replace_before_cron_replace: std::sync::Mutex<Option<CronAdmission>>,
    advance_before_cron_replace: std::sync::Mutex<Option<CronAdvance>>,
    lose_cron_advance_reply: AtomicBool,
    lose_child_reply: AtomicBool,
    hold_child_reply_ms: AtomicU64,
    /// 下一次 child 追加提交后，用这条连接锁住图行并持有给定时长，模拟其他事务挡住提示触发的领取。
    lock_graph_after_append: std::sync::Mutex<Option<(sea_orm::DatabaseConnection, Duration)>>,
    lose_map_checkpoint_reply: AtomicBool,
    pub(crate) corrupt_finish: AtomicBool,
    corrupt_claim: AtomicBool,
    panic_claim: AtomicBool,
    claim_limit: AtomicUsize,
    delay_claim_reply_ms: AtomicU64,
    /// 置位期间领到记录的领取已提交但不返回，用例在退出开始后再放行。
    hold_claim_reply: AtomicBool,
    slow_claim_ms: AtomicU64,
    slow_release_ms: AtomicU64,
    releases_in_flight: AtomicUsize,
    max_releases_in_flight: AtomicUsize,
    fail_renewals: AtomicUsize,
    /// 存储确认仍归本租约的续租次数，用例以它代替墙钟窗口。
    confirmed_renewals: AtomicUsize,
    fail_observations: AtomicUsize,
    corrupt_observations: AtomicBool,
    observations: AtomicUsize,
    fail_claims: AtomicUsize,
    interrupt_claims: AtomicBool,
    /// 下一次领到记录的领取交还它们并报告持锁跳过，模拟 SQLite 不会出现的「图行被其他事务锁住」。
    contend_next_claim: AtomicBool,
    fail_cron_scans: AtomicUsize,
    /// 注入失败的那次 cron 扫描与其后第一次扫描的时刻，用例据此量失败后的重扫间隔。
    cron_scan_retry: std::sync::Mutex<(Option<tokio::time::Instant>, Option<tokio::time::Instant>)>,
    corrupt_cron_scan: AtomicBool,
    claim_overshoot: AtomicUsize,
    claims_in_flight: AtomicUsize,
    max_claims_in_flight: AtomicUsize,
    inspections: std::sync::Mutex<std::collections::HashMap<TaskId, usize>>,
    graph_reads: std::sync::Mutex<Vec<(Option<u32>, usize)>>,
    /// 置位期间读回的图 child 状态都改写成 `Dead`，模拟存储记录被外部改写。
    dead_graph_children: AtomicBool,
    graph_appends: std::sync::Mutex<Vec<usize>>,
    /// 单根图已确认的连续前缀长度，回执丢失后的重试也可确认已提交的批次。
    graph_confirmed_len: AtomicUsize,
    graph_pending_reads: AtomicUsize,
    fail_checkpoints: AtomicUsize,
    lose_first_begin_replies: AtomicBool,
    hold_reply: std::sync::Mutex<Option<TaskStatus>>,
    first_begin_lease: std::sync::Mutex<Option<TaskLease>>,
    fail_finishes: AtomicUsize,
    lose_finish_replies: AtomicUsize,
    finish_race: std::sync::Mutex<Option<finish_identity::FinishRace>>,
    claimed: AtomicUsize,
    /// 每次领到记录的时刻，准入拒绝用例据此量相邻领取的间隔。
    claimed_at: std::sync::Mutex<Vec<tokio::time::Instant>>,
    fail_prunes: AtomicUsize,
    fail_first_cron_schedule: AtomicBool,
    failing_cron: std::sync::Mutex<Option<kxed_runtime::task::CronScheduleId>>,
    clock_offset_ms: AtomicI64,
    /// 还能成功几次 `cancel_cron`，用完后的取消都返回 `Unavailable`。
    cron_cancels_before_failure: AtomicUsize,
    /// 接下来几次 `cancel_cron` 返回 `Unavailable`，用完后照常取消。
    fail_cron_cancels: AtomicUsize,
    /// 还能成功几次死信重放的写入，用完后返回 `Unavailable`。
    pub(crate) requeues_before_failure: AtomicUsize,
}

/// 用例不测期限时，把租约与 control timeout 放宽到不会被满载下的真实存储写入超过。
pub(crate) fn untimed_settings() -> TaskSettings {
    let mut config = settings();
    config.storage_lease_duration = UNTESTED_LEASE;
    config.control_timeout = Some(UNTESTED_DEADLINE);
    config
}

pub(crate) async fn untimed_host(store: Arc<FaultStore>) -> Host {
    Host::with_settings(store, 1, untimed_settings()).await
}

/// drain 与停机先关外部接纳再开始等待：带已取消令牌的提交从「取消在先」变成 `Closed`，就是退出已开始的见证，且不写入任何记录。
pub(crate) async fn until_external_closed(service: &TaskService) {
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let submit = service
                .submit(probe.clone())
                .cancellation(cancelled.clone());
            match submit.await.map(|_| ()) {
                Err(TaskSubmitError::Closed) => return,
                Err(TaskSubmitError::CancelledBeforeAdmission) => {
                    tokio::time::sleep(Duration::from_millis(5)).await
                }
                other => panic!("{other:?}"),
            }
        }
    })
    .await
    .expect("external admission never closed");
}

impl FaultStore {
    pub(crate) fn new(inner: SqlTaskStore) -> Arc<Self> {
        Arc::new(Self {
            inner,
            lose_admission_reply: AtomicBool::new(false),
            hold_admission_reply: AtomicBool::new(false),
            drop_admission: AtomicBool::new(false),
            admitted: std::sync::Mutex::new(None),
            block_cancel: AtomicBool::new(false),
            corrupt_cancel: AtomicBool::new(false),
            lose_cancel_reply: AtomicBool::new(false),
            cancel_calls: AtomicUsize::new(0),
            block_finish: AtomicBool::new(false),
            finish_calls: AtomicUsize::new(0),
            lose_cron_registration_reply: AtomicBool::new(false),
            lose_cron_replace_reply: AtomicBool::new(false),
            fail_cron_clock: AtomicBool::new(false),
            lag_cron_clock_ms: AtomicI64::new(0),
            fail_clock_after_cron_replace: AtomicBool::new(false),
            replace_before_cron_replace: std::sync::Mutex::new(None),
            advance_before_cron_replace: std::sync::Mutex::new(None),
            lose_cron_advance_reply: AtomicBool::new(false),
            lose_child_reply: AtomicBool::new(false),
            hold_child_reply_ms: AtomicU64::new(0),
            lock_graph_after_append: std::sync::Mutex::new(None),
            lose_map_checkpoint_reply: AtomicBool::new(false),
            corrupt_finish: AtomicBool::new(false),
            corrupt_claim: AtomicBool::new(false),
            panic_claim: AtomicBool::new(false),
            claim_limit: AtomicUsize::new(usize::MAX),
            delay_claim_reply_ms: AtomicU64::new(0),
            hold_claim_reply: AtomicBool::new(false),
            slow_claim_ms: AtomicU64::new(0),
            slow_release_ms: AtomicU64::new(0),
            releases_in_flight: AtomicUsize::new(0),
            max_releases_in_flight: AtomicUsize::new(0),
            fail_renewals: AtomicUsize::new(0),
            confirmed_renewals: AtomicUsize::new(0),
            fail_observations: AtomicUsize::new(0),
            corrupt_observations: AtomicBool::new(false),
            observations: AtomicUsize::new(0),
            fail_claims: AtomicUsize::new(0),
            interrupt_claims: AtomicBool::new(false),
            contend_next_claim: AtomicBool::new(false),
            fail_cron_scans: AtomicUsize::new(0),
            cron_scan_retry: std::sync::Mutex::new((None, None)),
            corrupt_cron_scan: AtomicBool::new(false),
            claim_overshoot: AtomicUsize::new(0),
            claims_in_flight: AtomicUsize::new(0),
            max_claims_in_flight: AtomicUsize::new(0),
            inspections: std::sync::Mutex::new(std::collections::HashMap::new()),
            graph_reads: std::sync::Mutex::new(Vec::new()),
            dead_graph_children: AtomicBool::new(false),
            graph_appends: std::sync::Mutex::new(Vec::new()),
            graph_confirmed_len: AtomicUsize::new(0),
            graph_pending_reads: AtomicUsize::new(0),
            fail_checkpoints: AtomicUsize::new(0),
            lose_first_begin_replies: AtomicBool::new(false),
            hold_reply: std::sync::Mutex::new(None),
            first_begin_lease: std::sync::Mutex::new(None),
            fail_finishes: AtomicUsize::new(0),
            lose_finish_replies: AtomicUsize::new(0),
            finish_race: std::sync::Mutex::new(None),
            claimed: AtomicUsize::new(0),
            claimed_at: std::sync::Mutex::new(Vec::new()),
            fail_prunes: AtomicUsize::new(0),
            fail_first_cron_schedule: AtomicBool::new(false),
            failing_cron: std::sync::Mutex::new(None),
            clock_offset_ms: AtomicI64::new(0),
            cron_cancels_before_failure: AtomicUsize::new(usize::MAX),
            fail_cron_cancels: AtomicUsize::new(0),
            requeues_before_failure: AtomicUsize::new(usize::MAX),
        })
    }
}
