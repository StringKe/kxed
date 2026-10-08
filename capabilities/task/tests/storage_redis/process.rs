use super::graph_service::support::{Fold, Host as GraphHost, Pause};
use super::service_support::{options, settings, settled, Host, Probe};
use super::support::{until, Fixture};
use kxed_task::storage::RedisTaskStore;
use kxed_task::TaskOutcome;
use std::process::{Child, Command, Stdio};
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "child process entry of the storage_redis process tests"]
async fn worker_entry() {
    let namespace = std::env::var("KXED_REDIS_WORKER_NAMESPACE")
        .expect("KXED_REDIS_WORKER_NAMESPACE is set by Worker::start");
    let directory =
        std::path::PathBuf::from(std::env::var_os("KXED_REDIS_WORKER_DIRECTORY").unwrap());
    let config = kxed_task::storage::RedisTaskStoreConfig {
        url: std::env::var("KXED_TEST_TASK_REDIS_URL").unwrap().into(),
        namespace,
        ..Default::default()
    };
    let store = RedisTaskStore::connect(config).await.unwrap();
    if std::env::var_os("KXED_REDIS_WORKER_GRAPH").is_some() {
        let host = GraphHost::new(Arc::new(store), 1, settings()).await;
        super::service_support::until(|| host.stages.paused.load(Ordering::Acquire) > 0).await;
        std::fs::write(directory.join("started"), "started").unwrap();
        while !directory.join("resume").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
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
    host.state.gate.add_permits(1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    std::fs::write(
        directory.join("finished"),
        host.state.finished.load(Ordering::Acquire).to_string(),
    )
    .unwrap();
    host.service.shutdown().await.unwrap();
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
            .env("KXED_REDIS_WORKER_NAMESPACE", &fixture.config.namespace)
            .env("KXED_REDIS_WORKER_DIRECTORY", directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        if graph {
            command.env("KXED_REDIS_WORKER_GRAPH", "1");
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
        assert!(Command::new("kill")
            .arg(signal)
            .arg(self.0.id().to_string())
            .status()
            .unwrap()
            .success());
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
            .submit_after(
                Probe {
                    wait: true,
                    failures: 0,
                },
                Duration::from_millis(300),
                options(),
            )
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
                .submit_after(
                    input,
                    Duration::from_millis(300),
                    kxed_task::TaskOptions::default().with_max_result(512),
                )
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
                assert_eq!(task.result().await.unwrap().as_ref(), outcome.as_ref());
            } else {
                let _ = worker.0.wait().unwrap();
            }
            replacement.service.shutdown().await.unwrap();
            producer.service.shutdown().await.unwrap();
            fixture.close().await;
        }
    }
}
