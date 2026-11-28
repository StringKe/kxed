use super::worker::{ProcessTask, Worker, HOLD};
use crate::service_support::{settings, settled};
use crate::support::DatabaseFixture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::{TaskOutcome, TaskService};
use std::sync::Arc;
use std::time::Duration;

fn running(workers: &[Worker]) -> usize {
    workers
        .iter()
        .map(|worker| {
            let log = worker.log();
            log.matches("started:").count() - log.matches("finished:").count()
        })
        .sum()
}

// 持有者在 hold 文件删除前停在 started 之后，被杀时必定还占着互斥键；占用要等它的租约到期才让出。
#[tokio::test]
async fn three_processes_run_one_task_per_exclusive_key_and_a_killed_holder_releases_it() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let hold = directory.path().join(HOLD);
    std::fs::write(&hold, b"").unwrap();
    let producer = TaskService::with_storage(
        settings(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    producer.register_normal::<ProcessTask>().unwrap();
    let mut tasks = Vec::new();
    for _ in 0..3 {
        let task = producer
            .submit(ProcessTask { delay_ms: 600 })
            .max_result(128)
            .exclusive("ledger")
            .after(Duration::from_millis(300))
            .await
            .unwrap();
        tasks.push(task);
    }
    producer.shutdown().await.unwrap();
    let mut workers = Vec::new();
    for host in 1..=3 {
        workers.push(Worker::start(&fixture, directory.path(), host).await);
    }
    let holder = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            if let Some(index) = workers.iter().position(|w| w.log().contains("started:")) {
                return index;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(running(&workers), 1);
    let mut killed = workers.remove(holder);
    killed.signal("-KILL");
    killed.child.wait().unwrap();
    assert!(!killed.log().contains("finished:"));
    std::fs::remove_file(&hold).unwrap();
    let survivors = workers;
    let settle_all = async {
        for task in &tasks {
            let outcome = settled(task).await.unwrap();
            assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
        }
    };
    tokio::pin!(settle_all);
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            tokio::select! {
                () = &mut settle_all => return,
                () = tokio::time::sleep(Duration::from_millis(5)) => {
                    assert!(running(&survivors) <= 1, "two Tasks with the same exclusive key ran at once");
                }
            }
        }
    })
    .await
    .unwrap();
    let finished: usize = survivors
        .iter()
        .map(|worker| worker.log().matches("finished:").count())
        .sum();
    assert_eq!(finished, 3);
}
