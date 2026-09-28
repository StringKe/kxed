use super::cron::background::CronBackground;
use super::cron::fence::FenceTimer;
use super::execution::graph::{
    finish_graph_worker, run_child, run_mapper, run_reducer, GraphWorkerDone,
};
use super::execution::worker::{finish_worker, run_worker, WorkerDone};
use super::{admit_occurrence, send_handoff, CronAdmissionDone, RuntimeShared};
use crate::capacity::{CapacityLease, CapacityPool};
use crate::entry::{Entry, StoredOutcome, WorkItem};
use crate::{TaskFuture, TaskStatus};
use futures_util::StreamExt;
use std::future::pending;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

mod linked;
use linked::{next_linked, wait_linked};

/// schedule 模板的重宣告周期。够慢，不会让 mesh 被模板流量占住；够快，
/// 晚加入的进程在几十秒内就补齐本地 record，不会长期错过自己被判为 owner 的
/// schedule。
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
        // drain 只清掉窗口内无论如何都跑不完的定时项，窗口内到期的照常提升并执行；
        // retry 队列在 drain 期间完全不动，internal gate 仍然接纳它们。
        if shared.draining.load(Ordering::Acquire) {
            shared.cancel_scheduled_beyond_drain();
        }
        shared.promote_retries(now);
        if promotion.is_none() {
            if let Some((entry, work)) = shared.pop_due(now) {
                promoting = Some(entry.clone());
                promotion = Some(promote(entry, work, shared.ready_pool.clone()));
            }
        }
        let cron_budget = shared
            .settings
            .cron_scan_limit
            .saturating_sub(cron_admissions.len());
        if shared.external_open.load(Ordering::Acquire) {
            // 停摆检测必须排在本轮触发之前：先失效再决定触发，否则恢复的那一
            // 轮已经按过期认知跑掉了。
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
        while workers.len() < shared.settings.running_concurrency {
            let Some(execution) = shared.try_execution() else {
                break;
            };
            if let Some(job) = shared.pop_reducer() {
                workers.push(Box::pin(async move {
                    let _execution = execution;
                    SchedulerDone::Graph(run_reducer(job).await)
                }));
                continue;
            }
            if let Some((entry, work)) = shared.pop_ready() {
                if work.deadline.is_some_and(|deadline| now >= deadline) {
                    shared.finish(
                        entry,
                        TaskStatus::DeadlineExceeded,
                        StoredOutcome::DeadlineExceeded,
                    );
                    execution.discard();
                    continue;
                }
                shared.start_running(entry.clone());
                if work.runner.mode() == crate::TaskMode::Normal {
                    let adapter = shared.adapter.clone();
                    let metrics = shared.metrics.clone();
                    let default_remote_deadline = shared.settings.remote_execute_deadline;
                    let handoff_delay = shared.settings.storage_retry_backoff();
                    let app = shared.app.clone();
                    workers.push(Box::pin(async move {
                        let _execution = execution;
                        SchedulerDone::Normal(Box::new(
                            run_worker(
                                entry,
                                work,
                                adapter,
                                metrics,
                                default_remote_deadline,
                                handoff_delay,
                                app,
                            )
                            .await,
                        ))
                    }));
                } else {
                    let job = shared.start_graph(entry, work);
                    workers.push(Box::pin(async move {
                        let _execution = execution;
                        SchedulerDone::Graph(run_mapper(job).await)
                    }));
                }
                continue;
            }
            if let Some((root, work)) = shared.pop_graph_child(now) {
                let adapter = shared.adapter.clone();
                let metrics = shared.metrics.clone();
                let default_remote_deadline = shared.settings.remote_execute_deadline;
                workers.push(Box::pin(async move {
                    let _execution = execution;
                    SchedulerDone::Graph(
                        run_child(root, work, adapter, metrics, default_remote_deadline).await,
                    )
                }));
                continue;
            }
            execution.discard();
            break;
        }
        let timer = [
            shared.next_timer(promotion.is_none(), cron_admissions.is_empty()),
            Some(next_announce),
            fence.deadline(&shared),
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

/// 同一条 record 的 `admitting` 门保证它同时只有一个在飞 occurrence，
/// 跨 record 并发不共享可变状态，因此这里可以有界并发而不是单槽串行。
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

/// handoff 发送是尽力而为的旁路：driven 到完成只是为了让 metrics 落地，
/// 空集合时永远 pending，不占用 `select!` 的一个分支去空转。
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
