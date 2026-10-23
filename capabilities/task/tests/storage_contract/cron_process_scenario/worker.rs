use super::{Backend, CronProcessTask};
use crate::service_support::settings;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::storage::TaskStore;
use kxed_task::{TaskPlugin, TaskService};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

const HOST: &str = "KXED_TEST_TASK_CHILD_WORKER_HOST";
const DIRECTORY: &str = "KXED_TEST_TASK_CHILD_WORKER_DIRECTORY";
const SHUTDOWN_WINDOW: &str = "KXED_TEST_TASK_CHILD_WORKER_SHUTDOWN_MS";
/// 场景断言每个 occurrence 只执行一次，前提是在跑的租约不丢：共享 TiDB 在并发 DDL 下单条续租可编译 0.5s 以上，
/// 超过 400ms 的 control_timeout；1.5s 租期只容得下约 1s 的连续未确认，这里留出约 3s。租期在被测范围内：换进程接手要等它到期。
const WORKER_LEASE: Duration = Duration::from_millis(4500);

pub struct CronHost {
    pub host: u32,
    pub log: PathBuf,
}

pub(super) fn append(path: &Path, value: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    // 并发的 handler 写同一个文件：整行一次 append，分开写值与换行会让行交错。
    file.write_all(format!("{value}\n").as_bytes()).unwrap();
    file.sync_data().unwrap();
}

/// 子进程入口：看到 `{host}.drain` 时走 `PluginManager::shutdown`，与 App 收到 SIGTERM 后的 begin_drain、drain、shutdown 同一条路径。
pub async fn serve(store: Arc<dyn TaskStore>) {
    let host: u32 = std::env::var(HOST)
        .expect("KXED_TEST_TASK_CHILD_WORKER_HOST is set by CronWorker::start")
        .parse()
        .unwrap();
    let directory = PathBuf::from(std::env::var_os(DIRECTORY).expect("worker directory"));
    let mut manager = PluginManager::new();
    manager
        .provide(CronHost {
            host,
            log: directory.join(format!("{host}.log")),
        })
        .unwrap();
    let mut settings = settings();
    settings.storage_lease_duration = WORKER_LEASE;
    settings.concurrency = 2;
    settings.map_per_root_in_flight = 2;
    manager
        .register(TaskPlugin::new(settings).with_storage(store))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().get::<TaskService>().unwrap();
    service.register_normal::<CronProcessTask>().unwrap();
    std::fs::write(directory.join(format!("{host}.ready")), b"ready").unwrap();
    while !directory.join(format!("{host}.drain")).exists() {
        tokio::time::sleep(Duration::from_millis(20)).await;
        if !manager.readiness().is_ready() {
            panic!("worker health failed: {:?}", manager.shutdown().await);
        }
    }
    if let Some(window) = std::env::var_os(SHUTDOWN_WINDOW) {
        let millis: u64 = window.to_str().unwrap().parse().unwrap();
        manager.set_shutdown_timeout(Duration::from_millis(millis));
    }
    let exited = match manager.shutdown().await {
        Ok(()) => "ok".to_owned(),
        Err(error) => format!("err:{error}"),
    };
    std::fs::write(directory.join(format!("{host}.exited")), exited).unwrap();
}

pub struct CronWorker {
    pub child: Child,
    host: u32,
    directory: PathBuf,
}

impl CronWorker {
    pub async fn start(backend: &impl Backend, directory: &Path, host: u32) -> Self {
        Self::start_with(backend, directory, host, None).await
    }

    /// `shutdown_window` 替换 `PluginManager` 的停机总窗口，短于在飞 occurrence 时 drain 必然超时。
    pub async fn start_with(
        backend: &impl Backend,
        directory: &Path,
        host: u32,
        shutdown_window: Option<Duration>,
    ) -> Self {
        let mut command = backend.command();
        command
            .env(HOST, host.to_string())
            .env(DIRECTORY, directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        if let Some(window) = shutdown_window {
            command.env(SHUTDOWN_WINDOW, window.as_millis().to_string());
        }
        let mut worker = Self {
            child: command.spawn().unwrap(),
            host,
            directory: directory.to_owned(),
        };
        tokio::time::timeout(EVENT_LIMIT, async {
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

    pub fn signal(&mut self, signal: &str) {
        assert!(self.child.try_wait().unwrap().is_none());
        assert!(Command::new("kill")
            .arg(signal)
            .arg(self.child.id().to_string())
            .status()
            .unwrap()
            .success());
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.directory.join(format!("{}.log", self.host)))
            .unwrap_or_default()
    }

    pub fn drain(&self) {
        std::fs::write(
            self.directory.join(format!("{}.drain", self.host)),
            b"drain",
        )
        .unwrap();
    }

    /// 等子进程走完停机并退出，返回 `ok` 或 `err:<停机错误>`。
    pub async fn exited(&mut self) -> String {
        let status = tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                if let Some(status) = self.child.try_wait().unwrap() {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("drained worker exits");
        assert!(status.success(), "drained worker exited with {status}");
        std::fs::read_to_string(self.directory.join(format!("{}.exited", self.host))).unwrap()
    }
}

impl Drop for CronWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
