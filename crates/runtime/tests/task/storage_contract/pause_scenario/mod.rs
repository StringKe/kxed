mod storm;

use bytes::Bytes;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::storage::{TaskAdmission, TaskClaim, TaskLease, TaskStore};
use kxed_runtime::task::{TaskId, TaskStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use storm::{RETENTION, Tally, cancelling, verify};

const TASKS: usize = 50;
const CYCLES: usize = 3;
const STORM_WORKERS: u64 = 16;
const WARMUP: Duration = Duration::from_secs(1);
pub const PAUSE: Duration = Duration::from_secs(6);
/// 恢复期间单次健康探测可能挂住，逐次封顶后重试。
const HEALTH_PROBE: Duration = Duration::from_secs(5);

/// 容器会被 `docker pause`，只接受专用前缀的名字，避免冻结共享实例。
pub fn container(variable: &str, prefix: &str) -> String {
    let name = std::env::var(variable)
        .unwrap_or_else(|_| panic!("{variable} must name a dedicated container"));
    assert!(
        name.starts_with(prefix)
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'),
        "{variable}={name} is not a dedicated {prefix}* container"
    );
    name
}

/// 同一测试进程里冻结同一容器的用例必须串行，重复 pause 会失败，提前 unpause 会破坏另一用例的冻结窗口。
pub static EXCLUSIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub struct Paused<'a>(&'a str);

impl<'a> Paused<'a> {
    pub fn new(container: &'a str) -> Self {
        docker("pause", container);
        Self(container)
    }
}

impl Drop for Paused<'_> {
    fn drop(&mut self) {
        let status = std::process::Command::new("docker")
            .args(["unpause", self.0])
            .status();
        if !std::thread::panicking() {
            assert!(
                status.is_ok_and(|status| status.success()),
                "docker unpause {} failed",
                self.0
            );
        }
    }
}

fn docker(action: &str, container: &str) {
    let status = std::process::Command::new("docker")
        .args([action, container])
        .status()
        .unwrap();
    assert!(
        status.success(),
        "docker {action} {container} failed: {status}"
    );
}

pub fn result(id: TaskId) -> Bytes {
    Bytes::from(id.to_string())
}

/// `freeze` 冻结服务端约 `PAUSE` 后返回。冻结期间用随机期限取消读、开事务的 finish、健康检查与批量读；恢复后先只读先前的记录，再由另一连接池的 `writer` 提交并结束一批，受冲击的 `store` 必须并发读回先前与新增的全部记录，连接上残留的服务器端事务会让新增记录缺失。
pub async fn run(
    store: Arc<dyn TaskStore>,
    writer: Arc<dyn TaskStore>,
    admission: impl Fn() -> TaskAdmission,
    claim: TaskClaim,
    freeze: impl AsyncFn(),
) {
    let _exclusive = EXCLUSIVE.lock().await;
    let leases = Arc::new(seed(&*store, &admission, &claim).await);
    let ids: Vec<TaskId> = leases.iter().map(|lease| lease.id).collect();
    let mut failures = Vec::new();
    for cycle in 1..=CYCLES {
        let storm = Arc::new(Tally::default());
        let stop = Arc::new(AtomicBool::new(false));
        let workers: Vec<_> = (0..STORM_WORKERS)
            .map(|_| {
                tokio::spawn(cancelling(
                    store.clone(),
                    leases.clone(),
                    stop.clone(),
                    storm.clone(),
                ))
            })
            .collect();
        tokio::time::sleep(WARMUP).await;
        freeze().await;
        stop.store(true, Ordering::Relaxed);
        for worker in workers {
            worker.await.unwrap();
        }
        recovered(&*store).await;
        let primed = verify(store.clone(), Arc::new(ids.clone())).await;
        let mut checked: Vec<TaskId> = finished(&*writer, &admission, &claim)
            .await
            .iter()
            .map(|lease| lease.id)
            .collect();
        checked.extend(ids.iter().copied());
        let verify = verify(store.clone(), Arc::new(checked)).await;
        let report = format!(
            "cycle {cycle}: storm {}; primed {}; verify {}",
            storm.summary(),
            primed.summary(),
            verify.summary()
        );
        eprintln!("{report}");
        let counters = [&storm.missing, &storm.wrong, &primed.missing, &primed.wrong];
        let counters = counters.into_iter().chain([
            &primed.failed,
            &verify.missing,
            &verify.wrong,
            &verify.failed,
        ]);
        if counters.map(Tally::get).sum::<u64>() > 0 {
            failures.push(report);
        }
    }
    assert!(
        failures.is_empty(),
        "existing terminal Task records were misread after pause/unpause:\n{}",
        failures.join("\n")
    );
}

async fn seed(
    store: &dyn TaskStore,
    admission: &impl Fn() -> TaskAdmission,
    claim: &TaskClaim,
) -> Vec<TaskLease> {
    let leases = finished(store, admission, claim).await;
    let tally = Tally::default();
    for lease in &leases {
        tally.inspected(lease.id, store.inspect(lease.id).await);
    }
    assert_eq!(
        Tally::get(&tally.correct),
        TASKS as u64,
        "baseline before pause: {}",
        tally.summary()
    );
    leases
}

pub async fn finished(
    store: &dyn TaskStore,
    admission: &impl Fn() -> TaskAdmission,
    claim: &TaskClaim,
) -> Vec<TaskLease> {
    for _ in 0..TASKS {
        store.admit(admission()).await.unwrap();
    }
    let mut leases = Vec::with_capacity(TASKS);
    tokio::time::timeout(EVENT_LIMIT, async {
        while leases.len() < TASKS {
            for task in store.claim(claim.clone()).await.unwrap() {
                let lease = task.lease.unwrap();
                assert!(
                    store
                        .finish(lease, TaskStatus::Succeeded, result(lease.id), RETENTION)
                        .await
                        .unwrap()
                );
                leases.push(lease);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("admitted tasks must become claimable and finish");
    leases
}

/// 恢复后先等一次健康检查成功，把服务端重新可达与读错位区分开。
async fn recovered(store: &dyn TaskStore) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !matches!(
            tokio::time::timeout(HEALTH_PROBE, store.health()).await,
            Ok(Ok(()))
        ) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("store must become healthy after docker unpause");
}
