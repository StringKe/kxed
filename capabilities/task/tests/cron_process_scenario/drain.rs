use super::{advanced_once, exhausted, schedule, wait_occurrences, window, Backend, CronWorker};
use crate::service_support::{settled, until, until_async};
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::{CronMisfire, CronOccurrenceCursor, CronOverlap, TaskOutcome};
use std::collections::HashSet;
use std::time::Duration;

/// 远短于 `ABANDONED_MILLIS`，drain 必然超时，在飞 occurrence 被中止并交还。
const SHORT_SHUTDOWN: Duration = Duration::from_secs(1);
const ABANDONED_MILLIS: u64 = 4_000;
/// 远短于缺省停机窗口，drain 等它结束。
const COMPLETED_MILLIS: u64 = 1_500;
const CATCH_UP_MILLIS: u64 = 400;
const CATCH_UP_COUNT: i64 = 5;

/// drain 在 occurrence 执行中开始：窗口够长时由本进程结算，窗口不够时中止并由第二个进程重跑，两种结局都只结算一次、计划只推进一次。
pub async fn drained_executor_settles_once(backend: &impl Backend, window_expires: bool) {
    let store = backend.store();
    let directory = tempfile::tempdir().unwrap();
    let delay = if window_expires {
        ABANDONED_MILLIS
    } else {
        COMPLETED_MILLIS
    };
    let plan = schedule(&store, window(&*store, 1).await.0, delay).await;
    let shutdown = window_expires.then_some(SHORT_SHUTDOWN);
    let mut first = CronWorker::start_with(backend, directory.path(), 1, shutdown).await;
    let occurrences = wait_occurrences(&plan, 1).await;
    let task = occurrences[0].handle();
    until(|| first.log().contains(&format!("started:{}", task.id()))).await;
    first.drain();
    let second = CronWorker::start(backend, directory.path(), 2).await;
    let result = tokio::time::timeout(EVENT_LIMIT, settled(task))
        .await
        .unwrap()
        .unwrap();
    let exited = first.exited().await;
    let finished = format!("finished:{}", task.id());
    let (first_log, second_log) = (first.log(), second.log());
    let context =
        format!("first exited {exited}\nfirst log:\n{first_log}second log:\n{second_log}");
    if window_expires {
        assert_eq!(result.as_ref(), &TaskOutcome::Succeeded(2), "{context}");
        assert!(
            exited.starts_with("err:"),
            "drain past its window must report: {context}"
        );
        assert!(!first_log.contains("finished:"), "{context}");
        assert_eq!(second_log.matches(&finished).count(), 1, "{context}");
    } else {
        assert_eq!(result.as_ref(), &TaskOutcome::Succeeded(1), "{context}");
        assert_eq!(exited, "ok", "{context}");
        assert_eq!(first_log.matches(&finished).count(), 1, "{context}");
        assert!(!second_log.contains("started:"), "{context}");
    }
    advanced_once(&store, &plan).await;
}

/// `Queue` 让补跑逐个推进，第二个 occurrence 执行中开始 drain，打断落在补跑中途；换进程后补完全部积压，每个时刻恰好一个 occurrence、各结算一次。
pub async fn catch_up_interrupted_by_drain(backend: &impl Backend) {
    let store = backend.store();
    let directory = tempfile::tempdir().unwrap();
    let expression = window(&*store, CATCH_UP_COUNT)
        .await
        .0
        .with_misfire(CronMisfire::CatchUp)
        .with_overlap(CronOverlap::Queue);
    let plan = schedule(&store, expression, CATCH_UP_MILLIS).await;
    let stored = store.get_cron(plan.id()).await.unwrap().unwrap();
    let first_due = stored.next_due_unix_millis.unwrap();
    let last_due = first_due + (CATCH_UP_COUNT - 1) * 1_000;
    until_async(async || store.clock_unix_millis().await.unwrap() >= last_due + 100).await;
    let mut first = CronWorker::start(backend, directory.path(), 1).await;
    until(|| first.log().matches("started:").count() >= 2).await;
    first.drain();
    assert_eq!(first.exited().await, "ok");
    let interrupted = plan
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .len();
    assert!(
        interrupted < CATCH_UP_COUNT as usize,
        "drain landed after the backlog was already admitted: {interrupted}"
    );
    let second = CronWorker::start(backend, directory.path(), 2).await;
    let records = wait_occurrences(&plan, CATCH_UP_COUNT as usize).await;
    for record in &records {
        let result = tokio::time::timeout(EVENT_LIMIT, settled(record.handle()))
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(result.as_ref(), TaskOutcome::Succeeded(_)),
            "{result:?}"
        );
    }
    let records = plan
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap();
    let mut scheduled: Vec<i64> = records
        .iter()
        .map(|record| record.occurrence_id().scheduled_unix_millis())
        .collect();
    scheduled.sort_unstable();
    let expected: Vec<i64> = (0..CATCH_UP_COUNT)
        .map(|ordinal| first_due + ordinal * 1_000)
        .collect();
    assert_eq!(scheduled, expected);
    let ids: HashSet<String> = records
        .iter()
        .map(|record| record.task_id().to_string())
        .collect();
    assert_eq!(ids.len(), records.len());
    let logs = first.log() + &second.log();
    for id in &ids {
        assert_eq!(logs.matches(&format!("finished:{id}")).count(), 1, "{id}");
    }
    assert!(first.log().contains("finished:"));
    assert!(second.log().contains("finished:"));
    exhausted(&store, &plan).await;
}
