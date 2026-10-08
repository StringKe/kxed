use crate::support;

use kxed_task::{
    InstanceTrigger, MapReport, TaskFailure, TaskOptions, TaskOutcome, TaskService, TaskSettings,
};
use std::time::Duration;
use support::graph::{ChildBehavior, GraphChild, MapPlan};
use support::settle;

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 8;
    settings.ready_bytes = 16_384;
    settings.scheduled_items = 8;
    settings.scheduled_bytes = 16_384;
    settings.scheduled_horizon = Duration::from_secs(60);
    settings.running_concurrency = 2;
    settings.result_items = 8;
    settings.result_bytes = 16_384;
    settings.result_ttl = Duration::from_secs(30);
    settings.idempotency_items = 8;
    settings.idempotency_key_bytes = 1_024;
    settings.cron_schedules = 4;
    settings.cron_occurrences = 4;
    settings.graph_child_items = 4;
    settings.graph_child_payload_bytes = 4_096;
    settings.graph_child_result_items = 4;
    settings.graph_child_result_bytes = 4_096;
    settings.graph_per_root_children = 1;
    settings.graph_per_root_in_flight = 1;
    settings.graph_per_root_bytes = 1_024;
    settings.graph_total_bytes = 4_096;
    settings.graph_reorder_window = 1;
    settings.admission_deadline = Duration::from_secs(2);
    settings.control_deadline = Some(Duration::from_secs(2));
    settings
}

fn options() -> TaskOptions {
    TaskOptions::default().with_max_result(512)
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

/// `tasks.map.per_root_children` 是 root 生命周期内的累计上限，不只是同时占位的
/// item 预算：Map 模式的 child 终态即释放 root item，没有累计上限时 mapper 可以
/// 无限 emit，`keys` 随之无界增长。
#[tokio::test(start_paused = true)]
async fn per_root_children_caps_the_lifetime_accepted_count() {
    let mut limits = settings();
    limits.graph_per_root_children = 3;
    limits.graph_per_root_in_flight = 1;
    let service = service(limits);
    let handle = service
        .submit(
            map(vec![
                ("one", ChildBehavior::Ok(1)),
                ("two", ChildBehavior::Ok(2)),
                ("three", ChildBehavior::Ok(3)),
                ("four", ChildBehavior::Ok(4)),
                ("five", ChildBehavior::Ok(5)),
            ]),
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    settle().await;
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Map(
            "Map child exceeds graph capacity".to_owned()
        )),
        "已终态的 child 不得腾出累计名额"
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

async fn all_succeed(service: &TaskService, plans: Vec<MapPlan>) {
    let mut handles = Vec::new();
    for plan in plans {
        handles.push(
            service
                .submit(plan, InstanceTrigger::Now, options())
                .await
                .unwrap(),
        );
    }
    for handle in handles {
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, handle.result())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)),
            "{outcome:?}"
        );
    }
}

#[tokio::test]
async fn admitted_children_run_before_new_mappers_take_the_execution_slots() {
    let mut limits = settings();
    limits.graph_child_items = 2;
    limits.graph_per_root_children = 2;
    limits.graph_per_root_in_flight = 1;
    let service = service(limits);
    let plans = ["a", "b", "c"]
        .into_iter()
        .map(|root| {
            map(vec![
                (&*format!("{root}-1"), ChildBehavior::Ok(1)),
                (&*format!("{root}-2"), ChildBehavior::Ok(2)),
            ])
        })
        .collect();
    all_succeed(&service, plans).await;
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_mapper_waiting_for_child_capacity_lends_the_only_execution_slot() {
    let mut limits = settings();
    limits.running_concurrency = 1;
    limits.graph_child_items = 3;
    limits.graph_child_result_items = 1;
    limits.graph_per_root_children = 3;
    limits.graph_per_root_in_flight = 1;
    let service = service(limits);
    let plan = map(vec![
        ("one", ChildBehavior::Ok(1)),
        ("two", ChildBehavior::Ok(2)),
        ("three", ChildBehavior::Ok(3)),
    ]);
    all_succeed(&service, vec![plan]).await;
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
            &TaskOutcome::Succeeded(MapReport::checked(1, 0, 0, 0, 0, 0, 1).unwrap())
        );
    }
    service.shutdown().await.unwrap();
}
