use super::super::service_support::settings;
use super::super::support::{DatabaseFixture, connect};
use kxed_core::AppCtxAccess as _;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::UNTESTED_LEASE;
use kxed_runtime::task::storage::SqlTaskStore;
use kxed_runtime::task::{NormalTask, TaskCtx, TaskMode, TaskPlugin, TaskService, TaskSpec};
use sea_orm::DbBackend;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

pub(super) struct HostState {
    pub host: u32,
    pub log: PathBuf,
}

/// 目录里有这个文件时，`ProcessTask` 写下 started 后停住，测试据此确定被杀的进程正持有它领到的 Task。
pub const HOLD: &str = "hold";

#[derive(Clone, Serialize, Deserialize)]
pub struct ProcessTask {
    pub delay_ms: u64,
}

impl TaskSpec for ProcessTask {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 44_302;
    const NAME: &'static str = "test.stored-process";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for ProcessTask {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        let state = ctx.app().state::<HostState>().unwrap();
        append(&state.log, &format!("started:{}", ctx.id()));
        let hold = state.log.with_file_name(HOLD);
        while hold.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
        append(&state.log, &format!("finished:{}", ctx.id()));
        Ok(state.host)
    }
}

pub(super) fn append(path: &Path, value: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    // 多个 worker 进程写同一个文件：整行一次 append，分开写值与换行会让行交错。
    file.write_all(format!("{value}\n").as_bytes()).unwrap();
    file.sync_data().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "child process entry of the storage_sql process tests"]
async fn worker_entry() {
    let host: u32 = std::env::var("KXED_TEST_TASK_CHILD_WORKER_HOST")
        .expect("KXED_TEST_TASK_CHILD_WORKER_HOST is set by Worker::start")
        .parse()
        .unwrap();
    let directory =
        PathBuf::from(std::env::var_os("KXED_TEST_TASK_CHILD_WORKER_DIRECTORY").unwrap());
    let database = connect(&std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap()).await;
    let store = SqlTaskStore::new(
        database,
        std::env::var("KXED_TEST_TASK_CHILD_WORKER_NAMESPACE").unwrap(),
        kxed_core::audit::ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    if std::env::var_os("KXED_TEST_TASK_CHILD_CRON_WORKER").is_some() {
        crate::cron_process_scenario::serve(Arc::new(store)).await;
        return;
    }
    let mut manager = PluginManager::new();
    manager
        .provide(HostState {
            host,
            log: directory.join(format!("{host}.log")),
        })
        .unwrap();
    tokio::spawn(heartbeat(directory.join(format!("{host}.beat"))));
    if std::env::var_os("KXED_TEST_TASK_CHILD_REMOTE_RECEIVER").is_some() {
        super::remote::serve(store, manager, &directory, host).await;
        return;
    }
    let mut settings = settings();
    if let Some(lease) = std::env::var_os("KXED_TEST_TASK_CHILD_WORKER_LEASE_MS") {
        let millis = lease.to_str().unwrap().parse().unwrap();
        settings.storage_lease_duration = Duration::from_millis(millis);
    }
    settings.concurrency = 2;
    settings.map_per_root_in_flight = 2;
    if directory.join(super::graph_task::WAIT_FOR_JOINER).exists() {
        use kxed_runtime::task::{DEFAULT_TASK_QUEUE, QueueSettings};
        settings
            .queues
            .push(QueueSettings::new(DEFAULT_TASK_QUEUE, 1));
    }
    manager
        .register(TaskPlugin::new(settings).with_storage(Arc::new(store)))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().get::<TaskService>().unwrap();
    service.register_normal::<ProcessTask>().unwrap();
    service
        .register_normal::<super::checkpoint::Resumable>()
        .unwrap();
    service
        .register_map_reduce::<super::graph_task::ProcessFold>()
        .unwrap();
    std::fs::write(directory.join(format!("{host}.ready")), b"ready").unwrap();
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if !manager.readiness().is_ready() {
            panic!("worker health failed: {:?}", manager.shutdown().await);
        }
    }
}

/// 计数在 runtime 处理完一轮定时器后才前进：恢复后的进程若还在 poll 被接管的业务 future，它早已到期的 sleep 也在这几轮里被唤醒。
async fn heartbeat(path: PathBuf) {
    let staged = path.with_extension("beat.tmp");
    let mut beat = 0u64;
    loop {
        beat += 1;
        std::fs::write(&staged, beat.to_string()).unwrap();
        std::fs::rename(&staged, &path).unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

enum Mode {
    Local,
    Remote,
    Survivor,
}

pub struct Worker {
    pub child: Child,
    pub host: u32,
    directory: PathBuf,
}

impl Worker {
    pub async fn start(fixture: &DatabaseFixture, directory: &Path, host: u32) -> Self {
        Self::start_mode(fixture, directory, host, Mode::Local).await
    }

    pub async fn start_remote(fixture: &DatabaseFixture, directory: &Path, host: u32) -> Self {
        Self::start_mode(fixture, directory, host, Mode::Remote).await
    }

    /// 不被杀也不被暂停的进程用 `UNTESTED_LEASE`：机器过载时短租约会自行过期，多出的接管让用例结算成 `Lost`。
    pub async fn start_survivor(fixture: &DatabaseFixture, directory: &Path, host: u32) -> Self {
        Self::start_mode(fixture, directory, host, Mode::Survivor).await
    }

    async fn start_mode(
        fixture: &DatabaseFixture,
        directory: &Path,
        host: u32,
        mode: Mode,
    ) -> Self {
        let mut command = Command::new(std::env::current_exe().unwrap());
        match mode {
            Mode::Local => {}
            Mode::Remote => {
                command.env("KXED_TEST_TASK_CHILD_REMOTE_RECEIVER", "1");
            }
            Mode::Survivor => {
                command.env(
                    "KXED_TEST_TASK_CHILD_WORKER_LEASE_MS",
                    UNTESTED_LEASE.as_millis().to_string(),
                );
            }
        }
        let child = command
            .args([
                "--exact",
                "process::worker::worker_entry",
                "--include-ignored",
                "--nocapture",
            ])
            .env("KXED_TEST_TASK_DATABASE_URL", &fixture.url)
            .env("KXED_TEST_TASK_CHILD_WORKER_NAMESPACE", &fixture.namespace)
            .env("KXED_TEST_TASK_CHILD_WORKER_HOST", host.to_string())
            .env("KXED_TEST_TASK_CHILD_WORKER_DIRECTORY", directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut worker = Self {
            child,
            host,
            directory: directory.to_owned(),
        };
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while !worker.directory.join(format!("{host}.ready")).exists() {
                assert!(
                    worker.child.try_wait().unwrap().is_none(),
                    "worker exited before readiness"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        worker
    }

    pub async fn pause(&mut self, fixture: &DatabaseFixture) {
        // SQLite 无法撤销暂停进程的文件锁；WAL 下仅写事务阻塞其他连接，先占住写锁确保暂停不落在写事务中。
        let transaction = if fixture.database.get_database_backend() == DbBackend::Sqlite {
            Some(
                fixture
                    .database
                    .get_sqlite_connection_pool()
                    .begin_with("BEGIN IMMEDIATE")
                    .await
                    .unwrap(),
            )
        } else {
            None
        };
        self.signal("-STOP");
        if let Some(transaction) = transaction {
            transaction.rollback().await.unwrap();
        }
    }

    pub fn signal(&mut self, signal: &str) {
        assert!(self.child.try_wait().unwrap().is_none());
        assert!(
            Command::new("kill")
                .arg(signal)
                .arg(self.child.id().to_string())
                .status()
                .unwrap()
                .success()
        );
    }

    /// 发 SIGCONT 并等到恢复后的 runtime 又跑完两轮定时器，不按本机时钟估计进程已恢复多久。
    pub async fn resume(&mut self) {
        let before = self.beats();
        self.signal("-CONT");
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while self.beats() < before + 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the resumed worker never ran its timers");
    }

    fn beats(&self) -> u64 {
        std::fs::read_to_string(self.directory.join(format!("{}.beat", self.host)))
            .ok()
            .and_then(|beats| beats.parse().ok())
            .unwrap_or(0)
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.directory.join(format!("{}.log", self.host)))
            .unwrap_or_default()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
