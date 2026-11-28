use super::cron_process_scenario::{self as scenario, Backend};
use super::support::Fixture;
use kxed_runtime::task::storage::{RedisTaskStore, RedisTaskStoreConfig, TaskStore};
use std::process::Command;
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "child process entry of the storage_redis cron process tests"]
async fn worker_entry() {
    let config = RedisTaskStoreConfig::default()
        .with_url(
            std::env::var("KXED_TEST_TASK_REDIS_URL")
                .expect("KXED_TEST_TASK_REDIS_URL is inherited from the test process"),
        )
        .with_namespace(
            std::env::var("KXED_TEST_TASK_CHILD_WORKER_NAMESPACE")
                .expect("KXED_TEST_TASK_CHILD_WORKER_NAMESPACE is set by Backend::command"),
        );
    let store = RedisTaskStore::connect(config).await.unwrap();
    scenario::serve(Arc::new(store)).await;
}

impl Backend for Fixture {
    fn store(&self) -> Arc<dyn TaskStore> {
        Arc::new(self.store.clone())
    }

    /// `task-kv` 轮次的 `--skip process::worker_entry` 按子串同样跳过这个入口。
    fn command(&self) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "cron_process::worker_entry",
                "--include-ignored",
                "--nocapture",
            ])
            .env(
                "KXED_TEST_TASK_CHILD_WORKER_NAMESPACE",
                &self.config.namespace,
            );
        command
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn killed_cron_executor_recovers_the_same_occurrence_without_recreating_it() {
    let fixture = Fixture::new().await;
    scenario::killed_executor_recovers(&fixture).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn another_process_triggers_a_stopped_schedulers_plan_without_duplicates_on_resume() {
    let fixture = Fixture::new().await;
    scenario::stopped_scheduler_is_replaced(&fixture).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn multiple_processes_trigger_shared_schedules_once_and_distribute_their_tasks() {
    let fixture = Fixture::new().await;
    scenario::shared_schedules_trigger_once(&fixture).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_drained_executor_settles_its_in_flight_occurrence_once() {
    let fixture = Fixture::new().await;
    scenario::drained_executor_settles_once(&fixture, false).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn an_occurrence_abandoned_by_an_expired_drain_settles_on_another_process() {
    let fixture = Fixture::new().await;
    scenario::drained_executor_settles_once(&fixture, true).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn catch_up_interrupted_by_drain_fires_each_missed_occurrence_once() {
    let fixture = Fixture::new().await;
    scenario::catch_up_interrupted_by_drain(&fixture).await;
    fixture.close().await;
}
