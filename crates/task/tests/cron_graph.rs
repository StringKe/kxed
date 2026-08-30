mod support;

use kxed_task::{
    CronOccurrence, CronOccurrenceCursor, CronSchedule, MapReport, TaskFailure, TaskOutcome,
    TaskService, TaskSettings, TaskSpec,
};
use std::sync::atomic::Ordering;
use std::time::Duration;
use support::graph::{
    ChildBehavior, GraphChild, MapPlan, ReducePlan, ReduceSummary, REDUCE_CALLS, REDUCE_TEST,
};

fn settings() -> TaskSettings {
    TaskSettings {
        ready_items: 16,
        ready_bytes: 32_768,
        scheduled_items: 16,
        scheduled_bytes: 32_768,
        scheduled_horizon: Duration::from_secs(300),
        running_concurrency: 4,
        result_items: 16,
        result_bytes: 32_768,
        result_ttl: Duration::from_secs(5),
        idempotency_items: 32,
        idempotency_key_bytes: 8_192,
        cron_schedules: 8,
        cron_occurrences: 8,
        graph_child_items: 16,
        graph_child_payload_bytes: 16_384,
        graph_child_result_items: 16,
        graph_child_result_bytes: 16_384,
        graph_per_root_children: 8,
        graph_per_root_in_flight: 2,
        graph_per_root_bytes: 8_192,
        graph_total_bytes: 16_384,
        graph_reorder_window: 2,
        admission_deadline: Duration::from_secs(2),
        control_deadline: Duration::from_secs(2),
    }
}

fn schedule() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

async fn occurrence<T: TaskSpec>(handle: &kxed_task::CronHandle<T>) -> CronOccurrence<T> {
    for _ in 0..128 {
        if let Some(occurrence) = handle
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .into_iter()
            .next()
        {
            return occurrence;
        }
        tokio::task::yield_now().await;
    }
    panic!("Cron graph occurrence was not admitted");
}

#[tokio::test(start_paused = true)]
async fn cron_runs_map_root_and_preserves_children_failure_report() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
    let cron = service
        .schedule_cron(
            MapPlan {
                children: vec![
                    ("ok".to_owned(), ChildBehavior::Ok(1)),
                    ("failed".to_owned(), ChildBehavior::Err),
                ],
                seal: true,
                fail_mapper: false,
            },
            schedule(),
            support::options(512),
        )
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let result = occurrence(&cron).await.handle().result().await.unwrap();
    let report = MapReport::checked(1, 1, 0, 0, 0, 2).unwrap();
    assert_eq!(
        result.as_ref(),
        &TaskOutcome::Failed(TaskFailure::Children { report })
    );
    cron.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn cron_runs_mixed_map_reduce_exactly_once_in_ordinal_order() {
    let _guard = REDUCE_TEST.lock().await;
    REDUCE_CALLS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map_reduce::<ReducePlan>().unwrap();
    let cron = service
        .schedule_cron(
            ReducePlan {
                children: vec![
                    ("first".to_owned(), ChildBehavior::Err),
                    ("second".to_owned(), ChildBehavior::Ok(2)),
                ],
                seal: true,
                fail_mapper: false,
            },
            schedule(),
            support::options(1_024),
        )
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let result = occurrence(&cron).await.handle().result().await.unwrap();
    assert_eq!(
        result.as_ref(),
        &TaskOutcome::Succeeded(ReduceSummary {
            keys: vec!["first".to_owned(), "second".to_owned()],
            states: vec!["failed".to_owned(), "ok".to_owned()],
        })
    );
    assert_eq!(REDUCE_CALLS.load(Ordering::Acquire), 1);
    cron.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn empty_cron_graphs_follow_map_and_reduce_contracts() {
    let _guard = REDUCE_TEST.lock().await;
    REDUCE_CALLS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
    service.register_map_reduce::<ReducePlan>().unwrap();
    let map = service
        .schedule_cron(
            MapPlan {
                children: Vec::new(),
                seal: true,
                fail_mapper: false,
            },
            schedule(),
            support::options(512),
        )
        .await
        .unwrap();
    let reduce = service
        .schedule_cron(
            ReducePlan {
                children: Vec::new(),
                seal: true,
                fail_mapper: false,
            },
            schedule(),
            support::options(1_024),
        )
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        occurrence(&map)
            .await
            .handle()
            .result()
            .await
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded(MapReport::default())
    );
    assert_eq!(
        occurrence(&reduce)
            .await
            .handle()
            .result()
            .await
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded(ReduceSummary {
            keys: Vec::new(),
            states: Vec::new(),
        })
    );
    assert_eq!(REDUCE_CALLS.load(Ordering::Acquire), 1);
    map.cancel().await.unwrap();
    reduce.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}
