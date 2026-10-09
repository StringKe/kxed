use super::graph_service::support::{result, Fold, Host as GraphHost};
use super::metrics::sample;
use super::support::{admission, claim, DatabaseFixture, DATABASE_SLOTS};
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_task::storage::{Inspection, SqlTaskStore, SqlTaskStoreConfig, TaskStore, TaskStoreError};
use kxed_task::{
    InstanceTrigger, TaskHandle, TaskOptions, TaskOutcome, TaskStatus, TaskStatusError,
};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, TransactionTrait};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const STRESS: Duration = Duration::from_secs(3);
const FLOOD: Duration = Duration::from_secs(2);
const FLOOD_ADMISSION_DEADLINE: Duration = Duration::from_secs(1);
const GRAPH_OPERATIONS: &str = "kxed_task_storage_operations_total{operation=\"graph\"} ";

/// 连接池用例只在真实库轮次运行；变量缺失或指向 SQLite 都是轮次配置错误。
fn server_url() -> String {
    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL")
        .expect("KXED_TEST_TASK_DATABASE_URL must name the PostgreSQL or MySQL test database");
    assert!(
        !url.starts_with("sqlite:"),
        "pool cases need a server database"
    );
    url
}

/// 唯一的池连接被占住时，接纳与取消在等连接阶段到期，语句没有发出：返回确定未写入的 `Overloaded`，不是 `CommitUnknown`。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn admission_and_cancel_expiring_while_waiting_for_a_pool_connection_are_overloaded() {
    let url = server_url();
    let fixture = DatabaseFixture::new().await;
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(1)
        .min_connections(1)
        .sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    let store = SqlTaskStore::new(database.clone(), &fixture.namespace, ActorIdKind::BigInt)
        .await
        .unwrap();
    let admitted = store.admit(admission()).await.unwrap();
    let held = database.begin().await.unwrap();
    let deadline = || tokio::time::Instant::now() + Duration::from_millis(200);
    let queued = admission();
    let admit = store.admit_within(queued.clone(), deadline()).await;
    assert_eq!(admit, Err(TaskStoreError::Overloaded));
    let retention = Duration::from_secs(60);
    let result = "cancelled".into();
    let cancel = store.cancel_within(admitted, result, retention, Actor::system(), deadline());
    assert_eq!(cancel.await, Err(TaskStoreError::Overloaded));
    held.rollback().await.unwrap();
    assert!(store.get(queued.id).await.unwrap().is_none());
    let snapshot = store.inspect(admitted).await.unwrap().found().unwrap();
    assert!(!snapshot.status.is_terminal());
    database.close().await.unwrap();
}

/// 接纳全卡在行锁上时至多占 `max_connections - 1` 条连接，续租仍在 `control_deadline` 内确认。
/// SQLite 的接纳走 group commit 队列份额，不经这道许可，用例只在 PostgreSQL、MySQL 与 TiDB 上执行。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn lease_renewals_meet_control_deadline_under_an_admission_flood() {
    let url = server_url();
    let fixture = DatabaseFixture::new().await;
    let store = SqlTaskStore::connect(&SqlTaskStoreConfig {
        url: url.clone().into(),
        namespace: fixture.namespace.clone(),
        ..Default::default()
    })
    .await
    .unwrap();
    store.admit(admission()).await.unwrap();
    let claimed = store.claim(claim(1)).await.unwrap();
    let lease = claimed[0].lease.unwrap();
    let blocked = admission();
    store.admit(blocked.clone()).await.unwrap();
    let lock = fixture.database.begin().await.unwrap();
    let statement = format!(
        "UPDATE kxed_task_records SET generation = generation + 1 WHERE namespace = '{}' AND id = '{}'",
        fixture.namespace, blocked.id
    );
    lock.execute_unprepared(&statement).await.unwrap();
    let stop = Instant::now() + FLOOD;
    let flood: Vec<_> = (0..16)
        .map(|_| {
            let (store, blocked) = (store.clone(), blocked.clone());
            tokio::spawn(async move {
                while Instant::now() < stop {
                    let deadline = Instant::now() + FLOOD_ADMISSION_DEADLINE;
                    let admitted = store.admit_within(blocked.clone(), deadline).await;
                    assert!(
                        matches!(
                            admitted,
                            Ok(_)
                                | Err(TaskStoreError::Overloaded | TaskStoreError::CommitUnknown(_))
                        ),
                        "{admitted:?}"
                    );
                }
            })
        })
        .collect();
    let control_deadline = Duration::from_secs(1);
    while Instant::now() < stop {
        let renew = store.renew(lease, Duration::from_secs(30));
        assert_eq!(
            tokio::time::timeout(control_deadline, renew).await,
            Ok(Ok(true))
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    lock.rollback().await.unwrap();
    for admitter in flood {
        admitter.await.unwrap();
    }
    store.close().await.unwrap();
}

/// 单连接池里等待 child 的 root 每 1ms 轮询进度，并发的 status 与 inspect 仍在 `control_deadline` 内返回。
#[tokio::test]
async fn status_meets_control_deadline_while_root_polls_progress_current_thread() {
    status_under_progress_polling(1, 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_meets_control_deadline_while_root_polls_progress_multi_thread() {
    status_under_progress_polling(1, 1).await;
}

/// 多个等待 child 的 root 各自每 1ms 轮询进度、占满后台份额，status 与 inspect 仍有前台许可，在 `control_deadline` 内返回。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_meets_control_deadline_while_many_roots_poll_progress() {
    status_under_progress_polling(4, 8).await;
}

async fn status_under_progress_polling(max_connections: u32, roots: usize) {
    let _slot = DATABASE_SLOTS.acquire().await.unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tasks.sqlite");
    let store = SqlTaskStore::connect(&SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", path.display()).into(),
        namespace: uuid::Uuid::new_v4().to_string(),
        max_connections,
        ..Default::default()
    })
    .await
    .unwrap();
    let deadline = Duration::from_secs(1);
    let mut settings = super::service_support::settings();
    settings.running_concurrency = 4 * roots;
    settings.graph_per_root_in_flight = 4;
    settings.storage_lease_duration = Duration::from_secs(6);
    settings.storage_poll_interval = Some(Duration::from_millis(1));
    settings.control_deadline = Some(deadline);
    let host = GraphHost::new(Arc::new(store.clone()), 1, settings).await;
    let mut handles = Vec::new();
    for _ in 0..roots {
        let mut fold = Fold::new(2);
        fold.hold_children = true;
        let options = TaskOptions::default().with_max_result(512);
        let submitted = host.service.submit(fold, InstanceTrigger::Now, options);
        handles.push(submitted.await.unwrap());
    }
    waiting_children(&handles, &host).await;
    let polls = sample(&host.service, GRAPH_OPERATIONS);
    let stop = Instant::now() + STRESS;
    let callers: Vec<_> = (0..3)
        .map(|caller| {
            let (handle, store) = (handles[caller % roots].clone(), store.clone());
            tokio::spawn(async move {
                let mut tally = Tally::default();
                while Instant::now() < stop {
                    let started = Instant::now();
                    tally.status(handle.status().await, started);
                    let started = Instant::now();
                    let inspected =
                        tokio::time::timeout(deadline, store.inspect(handle.id())).await;
                    tally.inspect(inspected, started);
                }
                tally
            })
        })
        .collect();
    let mut total = Tally::default();
    for caller in callers {
        total.merge(caller.await.unwrap());
    }
    let polled = sample(&host.service, GRAPH_OPERATIONS) - polls;
    assert!(
        polled >= 100.0,
        "root polled graph progress {polled} times in {STRESS:?}"
    );
    assert!(total.reads > 0, "{total:?}");
    assert_eq!(
        (total.unavailable, total.unexpected.len()),
        (0, 0),
        "{total:?}"
    );
    host.children.gate.add_permits(2 * roots);
    for handle in &handles {
        assert!(matches!(
            result(handle).await.as_ref(),
            TaskOutcome::Succeeded(_)
        ));
    }
    host.service.shutdown().await.unwrap();
    for line in host
        .service
        .render_metrics()
        .lines()
        .filter(|line| line.starts_with("kxed_task_storage_errors_total{"))
        .filter(|line| !line.contains("operation=\"health\""))
    {
        assert!(line.ends_with(" 0"), "{line}");
    }
    store.close().await.unwrap();
}

async fn waiting_children(handles: &[TaskHandle<Fold>], host: &GraphHost) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        'poll: loop {
            tokio::time::sleep(Duration::from_millis(5)).await;
            if host.children.attempts.lock().unwrap().len() != 2 * handles.len() {
                continue;
            }
            for handle in handles {
                if handle.status().await != Ok(TaskStatus::WaitingChildren) {
                    continue 'poll;
                }
            }
            return;
        }
    })
    .await
    .unwrap();
}

#[derive(Debug, Default)]
struct Tally {
    reads: u64,
    unavailable: u64,
    slowest: Duration,
    unexpected: Vec<String>,
}

impl Tally {
    fn status(&mut self, status: Result<TaskStatus, TaskStatusError>, started: Instant) {
        self.slowest = self.slowest.max(started.elapsed());
        match status {
            Ok(TaskStatus::WaitingChildren) => self.reads += 1,
            Err(TaskStatusError::Storage(TaskStoreError::Unavailable)) => self.unavailable += 1,
            other => self.unexpected.push(format!("status {other:?}")),
        }
    }

    fn inspect(
        &mut self,
        inspected: Result<Result<Inspection, TaskStoreError>, tokio::time::error::Elapsed>,
        started: Instant,
    ) {
        self.slowest = self.slowest.max(started.elapsed());
        match inspected {
            Ok(Ok(Inspection::Found(snapshot)))
                if snapshot.status == TaskStatus::WaitingChildren =>
            {
                self.reads += 1
            }
            Err(_) | Ok(Err(TaskStoreError::Unavailable)) => self.unavailable += 1,
            Ok(Ok(Inspection::Found(snapshot))) => self
                .unexpected
                .push(format!("inspect {:?}", snapshot.status)),
            Ok(Ok(_)) => self.unexpected.push("inspect missing".to_owned()),
            Ok(Err(error)) => self.unexpected.push(format!("inspect {error:?}")),
        }
    }

    fn merge(&mut self, other: Tally) {
        self.reads += other.reads;
        self.unavailable += other.unavailable;
        self.slowest = self.slowest.max(other.slowest);
        self.unexpected.extend(other.unexpected);
    }
}
