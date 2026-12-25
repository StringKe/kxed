use super::support::{Fixture, admission, claim};
use kxed_runtime::task::storage::{
    CronAdmission, CronStore, GraphDefinition, GraphStore, TaskStore,
};
use kxed_runtime::task::{TaskMode, TaskStatus};
use std::time::Duration;

#[tokio::test]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER and KXED_TEST_TASK_REDIS_URL"]
async fn aof_restart_preserves_tasks_results_and_cron_cursor() {
    let container = std::env::var("KXED_TEST_TASK_REDIS_CONTAINER")
        .expect("dedicated restartable test container is required");
    assert!(
        container.starts_with("kxed-task-")
            && container
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    );
    let fixture = Fixture::new().await;
    let pending = admission();
    fixture.store.admit(pending.clone()).await.unwrap();
    let lease = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    fixture
        .store
        .open_graph(
            lease,
            GraphDefinition {
                mode: TaskMode::Map,
                child_type: super::support::declaration(),
                child_result_bytes: 64,
                max_children: 4,
                max_bytes: 1024,
                max_in_flight: 1,
                reorder_window: 1,
                cancelled_child_result: "cancelled".into(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    let complete = admission();
    fixture.store.admit(complete.clone()).await.unwrap();
    let completed = fixture
        .store
        .claim(claim(2))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    fixture
        .store
        .finish(
            completed,
            TaskStatus::Succeeded,
            "durable-result".into(),
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    let cron = fixture
        .store
        .register_cron(CronAdmission {
            id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
            task_type: super::support::declaration(),
            input: "cron".into(),
            fingerprint: [4; 32],
            first_due_unix_ms: 0,
            actor: kxed_core::audit::Actor::system(),
        })
        .await
        .unwrap();
    fixture.store.close().await.unwrap();
    assert!(
        std::process::Command::new("docker")
            .args([
                "restart",
                "--signal",
                "SIGKILL",
                "--timeout",
                "0",
                &container
            ])
            .status()
            .unwrap()
            .success()
    );
    use fred::interfaces::ClientLike;
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        fixture.client.wait_for_connect(),
    )
    .await
    .unwrap()
    .unwrap();
    let recovered = fixture.reconnect().await;
    assert_eq!(
        recovered
            .get(pending.id)
            .await
            .unwrap()
            .unwrap()
            .admission
            .input,
        pending.input
    );
    assert_eq!(
        recovered.get(complete.id).await.unwrap().unwrap().result,
        Some("durable-result".into())
    );
    assert_eq!(
        recovered
            .get_cron(cron.admission.id)
            .await
            .unwrap()
            .unwrap()
            .incarnation,
        cron.incarnation
    );
    assert_eq!(
        recovered
            .graph_progress(lease)
            .await
            .unwrap()
            .unwrap()
            .graph
            .emitted,
        0
    );
    recovered.close().await.unwrap();
    fixture.close().await;
}
