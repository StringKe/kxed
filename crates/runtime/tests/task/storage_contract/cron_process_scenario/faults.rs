use super::{advanced_once, schedule, schedule_all, wait_occurrences, window, Backend, CronWorker};
use crate::service_support::{settled, until, until_async};
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::TaskOutcome;
use std::collections::HashSet;

pub async fn killed_executor_recovers(backend: &impl Backend) {
    let store = backend.store();
    let directory = tempfile::tempdir().unwrap();
    let plan = schedule(&store, window(&*store, 1).await.0, 700).await;
    let mut first = CronWorker::start(backend, directory.path(), 1).await;
    let occurrences = wait_occurrences(&plan, 1).await;
    let task = occurrences[0].handle();
    until(|| first.log().contains(&format!("started:{}", task.id()))).await;
    first.signal("-KILL");
    let second = CronWorker::start(backend, directory.path(), 2).await;
    let result = tokio::time::timeout(EVENT_LIMIT, settled(task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded(2));
    assert!(!first.log().contains("finished:"));
    let finished = format!("finished:{}", task.id());
    assert_eq!(second.log().matches(&finished).count(), 1);
    advanced_once(&store, &plan).await;
}

/// 恢复后的调度者先执行完一份新计划，再断言它未重复执行已结算的 occurrence，以确认恢复后已完成计划扫描与任务领取。
pub async fn stopped_scheduler_is_replaced(backend: &impl Backend) {
    let store = backend.store();
    let directory = tempfile::tempdir().unwrap();
    let (expression, due) = window(&*store, 1).await;
    let plan = schedule(&store, expression, 10).await;
    let mut first = CronWorker::start(backend, directory.path(), 1).await;
    backend.pause(&mut first).await;
    until_async(async || store.clock_unix_ms().await.unwrap() >= due + 50).await;
    let mut second = CronWorker::start(backend, directory.path(), 2).await;
    let occurrences = wait_occurrences(&plan, 1).await;
    let task = occurrences[0].handle();
    let result = tokio::time::timeout(EVENT_LIMIT, settled(task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded(2));
    second.signal("-KILL");
    first.signal("-CONT");
    let witness = schedule(&store, window(&*store, 1).await.0, 10).await;
    let witnessed = wait_occurrences(&witness, 1).await;
    let result = tokio::time::timeout(EVENT_LIMIT, settled(witnessed[0].handle()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded(1));
    assert!(first.child.try_wait().unwrap().is_none());
    assert!(!first.log().contains(&format!("started:{}", task.id())));
    assert_eq!(first.log().matches("started:").count(), 1);
    assert_eq!(second.log().matches("finished:").count(), 1);
    advanced_once(&store, &plan).await;
}

pub async fn shared_schedules_trigger_once(backend: &impl Backend) {
    let store = backend.store();
    let directory = tempfile::tempdir().unwrap();
    let plans = schedule_all(&store, window(&*store, 1).await.0, 200..212).await;
    let first = CronWorker::start(backend, directory.path(), 1).await;
    let second = CronWorker::start(backend, directory.path(), 2).await;
    let mut executors = HashSet::new();
    for plan in &plans {
        let records = wait_occurrences(plan, 1).await;
        assert_eq!(records.len(), 1);
        let result = tokio::time::timeout(EVENT_LIMIT, settled(records[0].handle()))
            .await
            .unwrap()
            .unwrap();
        let TaskOutcome::Succeeded(host) = result.as_ref() else {
            panic!("{result:?}");
        };
        executors.insert(*host);
    }
    assert_eq!(executors, HashSet::from([1, 2]));
    let finished =
        first.log().matches("finished:").count() + second.log().matches("finished:").count();
    assert_eq!(finished, 12);
    for plan in &plans {
        advanced_once(&store, plan).await;
    }
}
