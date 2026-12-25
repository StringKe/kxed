use super::graph_service::support::{Fold, Host as GraphHost, Pause};
use super::service_support::{Host, Probe, settings, settled};
use super::support::{Fixture, until};
use kxed_runtime::task::TaskOutcome;
use kxed_runtime::task::storage::RedisTaskStore;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "child process entry of the storage_redis process tests"]
async fn worker_entry() {
    let namespace = std::env::var("KXED_TEST_TASK_CHILD_REDIS_NAMESPACE")
        .expect("KXED_TEST_TASK_CHILD_REDIS_NAMESPACE is set by Worker::start");
    let directory =
        std::path::PathBuf::from(std::env::var_os("KXED_TEST_TASK_CHILD_REDIS_DIRECTORY").unwrap());
    let config = kxed_runtime::task::storage::RedisTaskStoreConfig::default()
        .with_url(std::env::var("KXED_TEST_TASK_REDIS_URL").unwrap())
        .with_namespace(namespace);
    let store = RedisTaskStore::connect(config).await.unwrap();
    if std::env::var_os("KXED_TEST_TASK_CHILD_REDIS_GRAPH").is_some() {
        let host = GraphHost::new(Arc::new(store), 1, settings()).await;
        super::service_support::until(|| host.stages.paused.load(Ordering::Acquire) > 0).await;
        std::fs::write(directory.join("started"), "started").unwrap();
        while !directory.join("resume").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        host.service.shutdown().await.unwrap();
        std::fs::write(directory.join("finished"), "finished").unwrap();
        return;
    }
    let host = Host::new(Arc::new(store), 1).await;
    std::fs::write(directory.join("ready"), "ready").unwrap();
    super::service_support::until(|| !host.state.attempts.lock().unwrap().is_empty()).await;
    std::fs::write(directory.join("started"), "started").unwrap();
    while !directory.join("resume").exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // 停机等全部在途 attempt 结束才返回：之后读到的完成数已包含放行后可能被继续轮询的那一次。
    host.state.gate.add_permits(1);
    host.service.shutdown().await.unwrap();
    std::fs::write(
        directory.join("finished"),
        host.state.finished.load(Ordering::Acquire).to_string(),
    )
    .unwrap();
}

struct Worker(Child);
impl Worker {
    async fn start(fixture: &Fixture, directory: &std::path::Path, graph: bool) -> Self {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "process::worker_entry",
                "--include-ignored",
                "--nocapture",
            ])
            .env(
                "KXED_TEST_TASK_CHILD_REDIS_NAMESPACE",
                &fixture.config.namespace,
            )
            .env("KXED_TEST_TASK_CHILD_REDIS_DIRECTORY", directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        if graph {
            command.env("KXED_TEST_TASK_CHILD_REDIS_GRAPH", "1");
        }
        let mut worker = Self(command.spawn().unwrap());
        until(async || {
            assert!(worker.0.try_wait().unwrap().is_none());
            directory.join("started").exists()
        })
        .await;
        worker
    }

    fn signal(&mut self, signal: &str) {
        assert!(
            Command::new("kill")
                .arg(signal)
                .arg(self.0.id().to_string())
                .status()
                .unwrap()
                .success()
        );
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn killed_and_paused_workers_lose_their_lease_and_replacement_returns_the_result() {
    for signal in ["-KILL", "-STOP"] {
        let fixture = Fixture::new().await;
        let directory = tempfile::tempdir().unwrap();
        let producer = Host::new(Arc::new(fixture.store.clone()), 0).await;
        let task = producer
            .service
            .submit(Probe {
                wait: true,
                failures: 0,
            })
            .max_result(128)
            .after(Duration::from_millis(300))
            .await
            .unwrap();
        producer.service.shutdown().await.unwrap();
        let mut worker = Worker::start(&fixture, directory.path(), false).await;
        worker.signal(signal);
        let replacement = Host::new(Arc::new(fixture.reconnect().await), 2).await;
        replacement.state.gate.add_permits(1);
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap();
        // 接管已开始、未结算的 attempt 计为新 attempt。
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 1)));
        if signal == "-STOP" {
            std::fs::write(directory.path().join("resume"), "resume").unwrap();
            worker.signal("-CONT");
            until(async || directory.path().join("finished").exists()).await;
            assert_eq!(
                std::fs::read_to_string(directory.path().join("finished")).unwrap(),
                "0"
            );
            assert!(worker.0.wait().unwrap().success());
        } else {
            let _ = worker.0.wait().unwrap();
        }
        replacement.service.shutdown().await.unwrap();
        producer.service.shutdown().await.unwrap();
        fixture.close().await;
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn graph_workers_recover_after_kill_or_pause_at_map_seal_and_reduce() {
    for pause in [Pause::Map, Pause::Sealed, Pause::Reduce] {
        for signal in ["-KILL", "-STOP"] {
            let fixture = Fixture::new().await;
            let directory = tempfile::tempdir().unwrap();
            let producer = GraphHost::new(Arc::new(fixture.store.clone()), 0, settings()).await;
            let mut input = Fold::new(4);
            input.pause = pause;
            let task = producer
                .service
                .submit(input)
                .max_result(512)
                .after(Duration::from_millis(300))
                .await
                .unwrap();
            producer.service.shutdown().await.unwrap();
            let mut worker = Worker::start(&fixture, directory.path(), true).await;
            worker.signal(signal);
            let replacement =
                GraphHost::new(Arc::new(fixture.reconnect().await), 2, settings()).await;
            let outcome = super::graph_service::support::result(&task).await;
            let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
                panic!("{outcome:?}");
            };
            assert_eq!(summary.offset, 110);
            assert_eq!(
                summary
                    .children
                    .iter()
                    .map(|child| child.0.as_str())
                    .collect::<Vec<_>>(),
                ["0", "1", "2", "3"]
            );
            if matches!(pause, Pause::Reduce) {
                assert_eq!(replacement.stages.maps.load(Ordering::Acquire), 0);
            }
            if signal == "-STOP" {
                std::fs::write(directory.path().join("resume"), "resume").unwrap();
                worker.signal("-CONT");
                until(async || directory.path().join("finished").exists()).await;
                assert!(worker.0.wait().unwrap().success());
                assert_eq!(task.outcome().await.unwrap().as_ref(), outcome.as_ref());
            } else {
                let _ = worker.0.wait().unwrap();
            }
            replacement.service.shutdown().await.unwrap();
            producer.service.shutdown().await.unwrap();
            fixture.close().await;
        }
    }
}
