//! 执行中途被 SIGSTOP 冻结超过租期的投递：另一进程接手完成投递，原进程收到 SIGCONT 恢复后因租约失守中止本次执行。

use super::{runners, Node, Shared};
use crate::durable_event::task_state::drained;
use crate::durable_event::{count, record, wait_for};
use kxed::prelude::*;
use sea_orm::ConnectionTrait as _;
use std::path::Path as FsPath;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static STALL: AtomicBool = AtomicBool::new(false);
/// 短于租期：冻结超过租期再恢复时这次等待早已到点，只有租约检查能挡住业务 future 继续执行。
const STALL_FOR: Duration = Duration::from_secs(2);
const FREEZE_ATTEMPTS: usize = 200;

#[event]
pub struct Stalled {
    pub n: u64,
}

/// 冻结模式的进程先记 `stalled`，等 `STALL_FOR` 后才记 `stall-ran`；其余进程直接记 `stall-ran`。
#[on(Stalled, durable)]
async fn stalling(event: Stalled) -> std::result::Result<(), AppErr> {
    if STALL.load(Ordering::Relaxed) {
        record("stalled", event.n);
        tokio::time::sleep(STALL_FOR).await;
    }
    record("stall-ran", event.n);
    Ok(())
}

pub(super) fn stall() {
    STALL.store(true, Ordering::Relaxed);
}

pub(super) fn routes(router: &mut kxed::http::Router) {
    router.post("/stall/{n}", emit_stalled);
}

async fn emit_stalled(
    ctx: AppCtx,
    Path(n): Path<u64>,
) -> std::result::Result<&'static str, AppErr> {
    ctx.emit(Stalled { n }).await?;
    Ok("emitted")
}

fn signal(node: &Node, signal: &str) {
    let pid = node.child.id().to_string();
    let status = Command::new("kill").args([signal, &pid]).status();
    assert!(status.expect("kill").success(), "kill {signal} {pid}");
}

fn stopped(node: &Node) -> bool {
    let pid = node.child.id().to_string();
    let output = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid])
        .output();
    let state = output.expect("ps").stdout;
    state.trim_ascii_start().starts_with(b"T")
}

/// 共享 SQLite 文件上，冻结一个持写锁的进程会让其余进程的写入一直等到 SIGCONT，接手无从发生；
/// 所以进入停止状态后由本进程以零忙等抢一次写锁，抢不到就放行片刻再冻结。
async fn freeze(node: &Node, database: &FsPath) {
    let mut options = sea_orm::ConnectOptions::new(crate::durable_event::sqlite_url(database));
    options
        .max_connections(1)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(|options| options.busy_timeout(Duration::ZERO));
    let probe = sea_orm::Database::connect(options).await.expect("probe");
    for _ in 0..FREEZE_ATTEMPTS {
        signal(node, "-STOP");
        tokio::time::timeout(super::EVENT_LIMIT, async {
            while !stopped(node) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the node enters the stopped state");
        if probe.execute_unprepared("BEGIN IMMEDIATE").await.is_ok() {
            probe
                .execute_unprepared("ROLLBACK")
                .await
                .expect("rollback");
            probe.close().await.expect("close probe");
            return;
        }
        signal(node, "-CONT");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the node held the SQLite write lock at each of {FREEZE_ATTEMPTS} stops");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_delivery_frozen_past_its_lease_runs_once_on_another_process() {
    let shared = Shared::new();
    let frozen = shared.spawn_stalling("frozen").await;
    super::post(&frozen, "/stall/0").await;
    wait_for(
        &shared.log,
        "the frozen process starts the delivery",
        |log| count(log, "stalled", 0) == 1,
    )
    .await;
    freeze(&frozen, &shared.db()).await;

    // 接手进程在冻结之后才启动，这次投递只能经租约到期交给它。
    let taker = shared.spawn("taker", false, None).await;
    wait_for(&shared.log, "another process runs the delivery", |log| {
        count(log, "stall-ran", 0) == 1
    })
    .await;
    assert_eq!(runners(&shared.log, "stall-ran", 0), vec![taker.child.id()]);

    signal(&frozen, "-CONT");
    // 恢复后的进程可正常接纳并执行新投递，证明前序挂起的那次投递已被租约检查中止。
    super::post(&frozen, "/stall/1").await;
    wait_for(
        &shared.log,
        "a delivery emitted after SIGCONT runs",
        |log| count(log, "stall-ran", 1) == 1,
    )
    .await;
    drained(&[frozen.http, taker.http], 2).await;
    assert_eq!(
        runners(&shared.log, "stall-ran", 0),
        vec![taker.child.id()],
        "the resumed process must not finish the delivery it lost"
    );
    assert_eq!(
        count(&shared.log, "stalled", 0),
        1,
        "the delivery is not claimed again"
    );
    assert_eq!(count(&shared.log, "stall-ran", 1), 1);
}
