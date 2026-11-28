use crate::cron_process_scenario::{self as scenario, Backend, CronWorker};
use crate::support::DatabaseFixture;
use kxed_runtime::task::storage::TaskStore;
use sea_orm::DbBackend;
use std::process::Command;
use std::sync::Arc;

impl Backend for DatabaseFixture {
    fn store(&self) -> Arc<dyn TaskStore> {
        Arc::new(self.store.clone())
    }

    /// 复用 `process::worker::worker_entry`，`KXED_TEST_TASK_CHILD_CRON_WORKER` 让它进入共用场景的 worker。
    fn command(&self) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "process::worker::worker_entry",
                "--include-ignored",
                "--nocapture",
            ])
            .env("KXED_TEST_TASK_CHILD_CRON_WORKER", "1")
            .env("KXED_TEST_TASK_DATABASE_URL", &self.url)
            .env("KXED_TEST_TASK_CHILD_WORKER_NAMESPACE", &self.namespace);
        command
    }

    /// SQLite 无法撤销暂停进程的文件锁：先占住写锁，确保暂停不落在写事务中。
    async fn pause(&self, worker: &mut CronWorker) {
        let transaction = if self.database.get_database_backend() == DbBackend::Sqlite {
            Some(
                self.database
                    .get_sqlite_connection_pool()
                    .begin_with("BEGIN IMMEDIATE")
                    .await
                    .unwrap(),
            )
        } else {
            None
        };
        worker.signal("-STOP");
        if let Some(transaction) = transaction {
            transaction.rollback().await.unwrap();
        }
    }
}

#[tokio::test]
async fn killed_cron_executor_recovers_the_same_occurrence_without_recreating_it() {
    scenario::killed_executor_recovers(&DatabaseFixture::new().await).await;
}

#[tokio::test]
async fn another_process_triggers_a_stopped_schedulers_plan_without_duplicates_on_resume() {
    scenario::stopped_scheduler_is_replaced(&DatabaseFixture::new().await).await;
}

#[tokio::test]
async fn multiple_processes_trigger_shared_schedules_once_and_distribute_their_tasks() {
    scenario::shared_schedules_trigger_once(&DatabaseFixture::new().await).await;
}

#[tokio::test]
async fn a_drained_executor_settles_its_in_flight_occurrence_once() {
    scenario::drained_executor_settles_once(&DatabaseFixture::new().await, false).await;
}

#[tokio::test]
async fn an_occurrence_abandoned_by_an_expired_drain_settles_on_another_process() {
    scenario::drained_executor_settles_once(&DatabaseFixture::new().await, true).await;
}

#[tokio::test]
async fn catch_up_interrupted_by_drain_fires_each_missed_occurrence_once() {
    scenario::catch_up_interrupted_by_drain(&DatabaseFixture::new().await).await;
}
