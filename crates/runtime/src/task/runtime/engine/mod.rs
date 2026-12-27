use super::cron::background::CronBackground;
use super::cron::fence::FenceTimer;
use super::execution::graph::{GraphWorkerDone, finish_graph_worker};
use super::execution::worker::{WorkerDone, finish_worker};
use super::{CronAdmissionDone, RuntimeShared, admit_occurrence, send_handoff};
use crate::task::capacity::{CapacityLease, CapacityPool};
use crate::task::entry::{Entry, StoredOutcome, WorkItem};
use crate::task::{TaskFuture, TaskStatus};
use futures_util::StreamExt;
use std::future::pending;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::Instant;

mod launch;
mod linked;
use launch::{Launch, launch};
use linked::{next_linked, wait_linked};

/// schedule 模板的重宣告周期：控制 mesh 模板流量的同时让新加入进程及时补齐本地记录。
const CRON_ANNOUNCE_INTERVAL: Duration = Duration::from_secs(30);

pub(crate) async fn run_scheduler(shared: Arc<RuntimeShared>) {
    let mut workers =
        futures_util::stream::FuturesUnordered::<TaskFuture<'static, SchedulerDone>>::new();
    let mut linked = futures_util::stream::FuturesUnordered::new();
    let mut cron_handoffs =
        futures_util::stream::FuturesUnordered::<TaskFuture<'static, ()>>::new();
    let mut promotion: Option<TaskFuture<'static, PromotionDone>> = None;
    let mut promoting: Option<Arc<Entry>> = None;
    let mut cron_admissions =
        futures_util::stream::FuturesUnordered::<TaskFuture<'static, CronAdmissionDone>>::new();
    let mut next_announce = Instant::now() + CRON_ANNOUNCE_INTERVAL;
    let mut fence = FenceTimer::new(Instant::now());
    let background = CronBackground::new();
    let mut child_streak = 0;
    let mut was_scheduling_active = true;
    loop {
        let now = Instant::now();
        shared.expire_results(now);
        shared.expire_ready_deadlines(now);
        shared.settle_graphs(now);
        for entry in shared.take_linked() {
            linked.push(wait_linked(entry));
        }
        if shared.stopping.load(Ordering::Acquire) {
            if let Some(entry) = promoting.take() {
                shared.cancel(&entry);
            }
            promotion.take();
            cron_admissions.clear();
            // 先析构 handler 再落 Cancelled：持久结算方以 entry 终态判定 handler 已停下，之后才释放记录。
            workers.clear();
            shared.cancel_all();
            linked.clear();
            cron_handoffs.clear();
            shared.expire_all();
            break;
        }
        if shared.draining.load(Ordering::Acquire) {
            shared.cancel_waiting_beyond_drain();
        }
        shared.promote_retries(now);
        if promotion.is_none()
            && let Some((entry, work)) = shared.pop_due(now)
        {
            promoting = Some(entry.clone());
            promotion = Some(promote(entry, work, shared.ready_pool.clone()));
        }
        let cron_budget = shared
            .settings
            .cron_scan_limit
            .saturating_sub(cron_admissions.len());
        let scheduling_active =
            shared.external_open.load(Ordering::Acquire) && !shared.is_task_draining();
        if scheduling_active {
            if !was_scheduling_active {
                fence.reset(now);
            }
            // 停摆检测排在本轮触发之前，避免恢复首轮按过期认知触发。
            if let Some(stalled) = fence.tick(now, &shared) {
                background.on_heartbeat(stalled, &shared, &mut cron_handoffs);
            }
            if cron_budget > 0 {
                let mut handoffs = Vec::new();
                let due = shared.cron.take_due_owned(
                    now,
                    shared.cron_placement.as_ref(),
                    &shared.settings,
                    &shared.metrics,
                    &mut handoffs,
                    cron_budget,
                );
                for intent in handoffs {
                    cron_handoffs.push(send_handoff(shared.clone(), intent));
                }
                for pending in due {
                    cron_admissions.push(Box::pin(admit_occurrence(shared.clone(), pending)));
                }
            }
            if now >= next_announce {
                next_announce = now + CRON_ANNOUNCE_INTERVAL;
                background.on_announce(&shared, &mut cron_handoffs);
            }
        }
        was_scheduling_active = scheduling_active;
        while let Some(execution) = shared.try_execution() {
            match launch(&shared, execution, now, &mut child_streak) {
                Launch::Worker(worker) => workers.push(worker),
                Launch::Settled => {}
                Launch::Idle => break,
            }
        }
        // 暂停期间仅保留仍可推进的时间源，避免过期定时源在 select! 中空转占满 CPU。
        let timer = [
            shared.next_timer(
                promotion.is_none(),
                scheduling_active && cron_admissions.is_empty(),
            ),
            scheduling_active.then_some(next_announce),
            scheduling_active.then(|| fence.deadline(&shared)).flatten(),
        ]
        .into_iter()
        .flatten()
        .min();
        tokio::select! {
            done = next_worker(&mut workers) => finish_done(&shared, done),
            entry = next_linked(&mut linked) => {
                if let Some(entry) = entry {
                    shared.cancel(&entry);
                }
            },
            done = next_promotion(&mut promotion) => {
                promotion.take();
                promoting = None;
                finish_promotion(&shared, done);
            }
            _ = next_cron_admission(&mut cron_admissions) => {}
            _ = next_cron_handoff(&mut cron_handoffs) => {},
            _ = wait_timer(timer) => {},
            _ = shared.notify.notified() => {},
        }
    }
}

fn promote(
    entry: Arc<Entry>,
    work: WorkItem,
    pool: CapacityPool,
) -> TaskFuture<'static, PromotionDone> {
    Box::pin(async move {
        let result = if entry.cancellation.is_cancelled() {
            PromotionResult::Cancelled
        } else if let Some(deadline) = work.deadline {
            tokio::select! {
                biased;
                _ = entry.cancellation.cancelled() => PromotionResult::Cancelled,
                result = super::run_before_deadline(Some(deadline), pool.acquire_raw(work.payload.len())) => {
                    match result {
                        Err(_) => PromotionResult::Deadline,
                        Ok(Ok(lease)) => PromotionResult::Ready(lease),
                        Ok(Err(_)) => PromotionResult::Lost,
                    }
                }
            }
        } else {
            tokio::select! {
                biased;
                _ = entry.cancellation.cancelled() => PromotionResult::Cancelled,
                result = pool.acquire_raw(work.payload.len()) => match result {
                    Ok(lease) => PromotionResult::Ready(lease),
                    Err(_) => PromotionResult::Lost,
                }
            }
        };
        PromotionDone {
            entry,
            work,
            result,
        }
    })
}

struct PromotionDone {
    entry: Arc<Entry>,
    work: WorkItem,
    result: PromotionResult,
}

enum PromotionResult {
    Ready(CapacityLease),
    Cancelled,
    Deadline,
    Lost,
}

fn finish_promotion(shared: &RuntimeShared, mut done: PromotionDone) {
    match done.result {
        PromotionResult::Ready(lease) => {
            done.work.payload_lease = lease;
            if done.entry.put_promoted_work(done.work) {
                shared.push_ready(done.entry);
            } else {
                // entry 已在别处结算，不进 ready；登记必须在这里放开，不能依赖结算方顺手清。
                shared.clear_promoting(done.entry.id);
            }
        }
        PromotionResult::Cancelled => {
            shared.finish(done.entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        }
        PromotionResult::Deadline => {
            shared.finish(
                done.entry,
                TaskStatus::DeadlineExceeded,
                StoredOutcome::DeadlineExceeded,
            );
        }
        PromotionResult::Lost => {
            shared.finish(done.entry, TaskStatus::Lost, StoredOutcome::Lost);
        }
    }
}

async fn next_worker(
    workers: &mut futures_util::stream::FuturesUnordered<TaskFuture<'static, SchedulerDone>>,
) -> SchedulerDone {
    if workers.is_empty() {
        pending().await
    } else {
        workers.next().await.expect("worker set is non-empty")
    }
}

enum SchedulerDone {
    Normal(Box<WorkerDone>),
    Graph(GraphWorkerDone),
}

fn finish_done(shared: &RuntimeShared, done: SchedulerDone) {
    match done {
        SchedulerDone::Normal(done) => finish_worker(shared, *done),
        SchedulerDone::Graph(done) => finish_graph_worker(shared, done),
    }
}

async fn next_promotion(
    promotion: &mut Option<TaskFuture<'static, PromotionDone>>,
) -> PromotionDone {
    match promotion {
        Some(future) => future.await,
        None => pending().await,
    }
}

/// 单条 record 的 `admitting` 门保证同时仅一个在途 occurrence，跨 record 之间有界并发。
async fn next_cron_admission(
    admissions: &mut futures_util::stream::FuturesUnordered<TaskFuture<'static, CronAdmissionDone>>,
) {
    if admissions.is_empty() {
        pending().await
    } else {
        admissions
            .next()
            .await
            .expect("cron admission set is non-empty");
    }
}

/// handoff 发送驱动到完成以落盘指标；空集合保持 pending，避免在 `select!` 中空转。
async fn next_cron_handoff(
    handoffs: &mut futures_util::stream::FuturesUnordered<TaskFuture<'static, ()>>,
) {
    if handoffs.is_empty() {
        pending().await
    } else {
        handoffs.next().await.expect("handoff set is non-empty");
    }
}

async fn wait_timer(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => pending().await,
    }
}
