mod support;

use kxed_task::{
    InstanceTrigger, MapReport, TaskFailure, TaskOptions, TaskOutcome, TaskService, TaskSettings,
};
use std::time::Duration;
use support::graph::{ChildBehavior, GraphChild, MapPlan};
use support::settle;

fn settings() -> TaskSettings {
    TaskSettings {
        ready_items: 8,
        ready_bytes: 16_384,
        scheduled_items: 8,
        scheduled_bytes: 16_384,
        scheduled_horizon: Duration::from_secs(60),
        running_concurrency: 2,
        result_items: 8,
        result_bytes: 16_384,
        result_ttl: Duration::from_secs(30),
        idempotency_items: 8,
        idempotency_key_bytes: 1_024,
        cron_schedules: 4,
        cron_occurrences: 4,
        graph_child_items: 4,
        graph_child_payload_bytes: 4_096,
        graph_child_result_items: 4,
        graph_child_result_bytes: 4_096,
        graph_per_root_children: 1,
        graph_per_root_in_flight: 1,
        graph_per_root_bytes: 1_024,
        graph_total_bytes: 4_096,
        graph_reorder_window: 1,
        admission_deadline: Duration::from_secs(2),
        control_deadline: Duration::from_secs(2),
    }
}

fn options() -> TaskOptions {
    TaskOptions::new(512).unwrap()
}

fn map(children: Vec<(&str, ChildBehavior)>) -> MapPlan {
    MapPlan {
        children: children
            .into_iter()
            .map(|(key, behavior)| (key.to_owned(), behavior))
            .collect(),
        seal: true,
        fail_mapper: false,
    }
}

fn service(limits: TaskSettings) -> TaskService {
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
    service
}

#[tokio::test(start_paused = true)]
async fn per_root_child_capacity_backpressures_until_admission_deadline() {
    let service = service(settings());
    let handle = service
        .submit(
            map(vec![
                ("held", ChildBehavior::Gate(101, 1)),
                ("blocked", ChildBehavior::Ok(2)),
            ]),
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    settle().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Map("Map child admission timed out".to_owned()))
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn per_root_graph_bytes_fail_before_accepting_an_oversized_child() {
    let mut limits = settings();
    limits.graph_per_root_bytes = 128;
    let service = service(limits);
    let handle = service
        .submit(
            map(vec![("too-large", ChildBehavior::Ok(1))]),
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Map(
            "Map child exceeds graph capacity".to_owned()
        ))
    );
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn terminal_graph_releases_every_child_capacity_layer() {
    let mut limits = settings();
    limits.graph_child_items = 1;
    limits.graph_child_result_items = 1;
    let service = service(limits);
    for key in ["first", "second"] {
        let handle = service
            .submit(
                map(vec![(key, ChildBehavior::Ok(1))]),
                InstanceTrigger::Now,
                options(),
            )
            .await
            .unwrap();
        assert_eq!(
            handle.result().await.unwrap().as_ref(),
            &TaskOutcome::Succeeded(MapReport::checked(1, 0, 0, 0, 0, 1).unwrap())
        );
    }
    service.shutdown().await.unwrap();
}
