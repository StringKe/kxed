//! 调用方事务内接纳（`.within`）的进程在提交前后被 SIGKILL：提交前不留下 Task，提交后由另一个进程恰好执行一次。
//! 子进程是同一个用例按 `KXED_TEST_TASK_CHILD_WITHIN` 重跑自己，接纳后写下标记文件等父进程杀掉；它不领取 default 队列，只接纳不执行。

use super::super::service_support::{EVENT_LIMIT, settings, until};
use super::super::support::{DatabaseFixture, connect};
use super::worker::{HostState, ProcessTask, Worker};
use kxed_core::plugin::PluginManager;
use kxed_runtime::task::storage::{BeginWrite, SqlTaskStore, TaskStore};
use kxed_runtime::task::{DEFAULT_TASK_QUEUE, QueueSettings, TaskId, TaskService, TaskStatus};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const ROLE: &str = "KXED_TEST_TASK_CHILD_WITHIN";
/// 被杀的接纳与见证任务都延后这段时间到期，见证任务被执行完说明领取已扫过前者本该到期的时刻。
const DUE: Duration = Duration::from_secs(1);

/// 子进程：在调用方事务里接纳一个 Task，按角色提交或不提交，写下 TaskId 后挂起。
async fn admit_within(commit: bool) {
    let directory = std::path::PathBuf::from(
        std::env::var_os("KXED_TEST_TASK_CHILD_WORKER_DIRECTORY").unwrap(),
    );
    let database = connect(&std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap()).await;
    let namespace = std::env::var("KXED_TEST_TASK_CHILD_WORKER_NAMESPACE").unwrap();
    let store = SqlTaskStore::new(
        database.clone(),
        namespace,
        kxed_core::audit::ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let mut manager = PluginManager::new();
    let log = directory.join("0.log");
    manager.provide(HostState { host: 0, log }).unwrap();
    let mut admitting = settings();
    admitting.queues = vec![QueueSettings::new(DEFAULT_TASK_QUEUE, 1).with_consume(false)];
    let service = TaskService::with_sql_storage(admitting, manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<ProcessTask>().unwrap();
    let transaction = database.begin_write().await.unwrap();
    let handle = service
        .submit(ProcessTask { delay_ms: 0 })
        .max_result(128)
        .after(DUE)
        .within(&transaction)
        .await
        .unwrap();
    if commit {
        transaction.commit().await.unwrap();
    }
    let staged = directory.join("admitted.next");
    std::fs::write(&staged, handle.id().to_string()).unwrap();
    std::fs::rename(staged, directory.join("admitted")).unwrap();
    std::future::pending::<()>().await;
}

/// 拉起扮演 `role` 的子进程，等它写下 TaskId 后 SIGKILL。
async fn killed_after_admission(
    fixture: &DatabaseFixture,
    directory: &Path,
    case: &str,
    role: &str,
) -> TaskId {
    let mut child: Child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("process::within::{case}"),
            "--nocapture",
        ])
        .env(ROLE, role)
        .env("KXED_TEST_TASK_DATABASE_URL", &fixture.url)
        .env("KXED_TEST_TASK_CHILD_WORKER_NAMESPACE", &fixture.namespace)
        .env("KXED_TEST_TASK_CHILD_WORKER_DIRECTORY", directory)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let marker = directory.join("admitted");
    until(|| marker.exists() || child.try_wait().unwrap().is_some()).await;
    assert!(
        child.try_wait().unwrap().is_none(),
        "the admitting process exited"
    );
    let id = std::fs::read_to_string(&marker).unwrap().parse().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    id
}

async fn producer(fixture: &DatabaseFixture) -> TaskService {
    let service = TaskService::with_storage(
        settings(),
        Default::default(),
        std::sync::Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    service.register_normal::<ProcessTask>().unwrap();
    service
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_within_admission_killed_before_commit_leaves_no_task() {
    const CASE: &str = "a_within_admission_killed_before_commit_leaves_no_task";
    if std::env::var_os(ROLE).is_some() {
        return Box::pin(admit_within(false)).await;
    }
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let id = killed_after_admission(&fixture, directory.path(), CASE, "hold").await;
    assert!(fixture.store.get(id).await.unwrap().is_none());
    // 见证任务与被杀的接纳同样晚 DUE 到期；它被另一个进程执行完时，领取已扫过被杀接纳本该到期的时刻。
    let producer = producer(&fixture).await;
    let witness = producer
        .submit(ProcessTask { delay_ms: 0 })
        .max_result(128)
        .after(DUE)
        .await
        .unwrap();
    producer.shutdown().await.unwrap();
    let worker = Worker::start(&fixture, directory.path(), 1).await;
    until(|| worker.log().contains(&format!("finished:{}", witness.id()))).await;
    assert!(fixture.store.get(id).await.unwrap().is_none());
    assert!(!worker.log().contains(&id.to_string()), "{}", worker.log());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_within_admission_killed_after_commit_runs_exactly_once() {
    const CASE: &str = "a_within_admission_killed_after_commit_runs_exactly_once";
    if std::env::var_os(ROLE).is_some() {
        return Box::pin(admit_within(true)).await;
    }
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let id = killed_after_admission(&fixture, directory.path(), CASE, "commit").await;
    let committed = fixture
        .store
        .get(id)
        .await
        .unwrap()
        .expect("the committed Task survives its process");
    assert_eq!(committed.status, TaskStatus::Scheduled);
    let worker = Worker::start(&fixture, directory.path(), 1).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while fixture.store.get(id).await.unwrap().unwrap().status != TaskStatus::Succeeded {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let log = worker.log();
    assert_eq!(log.matches(&format!("started:{id}")).count(), 1, "{log}");
    assert_eq!(log.matches(&format!("finished:{id}")).count(), 1, "{log}");
    let killed = std::fs::read_to_string(directory.path().join("0.log")).unwrap_or_default();
    assert!(!killed.contains(&id.to_string()), "{killed}");
}
