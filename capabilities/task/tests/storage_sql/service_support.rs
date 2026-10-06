use kxed_core::plugin::PluginManager;
use kxed_task::storage::{TaskStore, TaskStoreError};
use kxed_task::{
    NormalTask, ResultReadError, TaskCtx, TaskHandle, TaskMode, TaskOptions, TaskResult,
    TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct ProbeState {
    pub host: u32,
    pub attempts: Mutex<Vec<u32>>,
    pub origins: Mutex<Vec<kxed_task::TaskOrigin>>,
    pub gate: tokio::sync::Semaphore,
    pub finished: AtomicUsize,
    pub finished_ids: Mutex<Vec<kxed_task::TaskId>>,
    pub dropped: AtomicUsize,
}

impl ProbeState {
    pub fn new(host: u32) -> Self {
        Self {
            host,
            attempts: Mutex::new(Vec::new()),
            origins: Mutex::new(Vec::new()),
            gate: tokio::sync::Semaphore::new(0),
            finished: AtomicUsize::new(0),
            finished_ids: Mutex::new(Vec::new()),
            dropped: AtomicUsize::new(0),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Probe {
    pub wait: bool,
    pub failures: u32,
}

impl TaskSpec for Probe {
    type Output = (u32, u32);
    type Error = String;
    const KEY: u64 = 44_301;
    const IDENTITY: &'static str = "test.stored-probe";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

struct DropProbe(Arc<ProbeState>);

impl Drop for DropProbe {
    fn drop(&mut self) {
        self.0.dropped.fetch_add(1, Ordering::AcqRel);
    }
}

impl NormalTask for Probe {
    async fn run(self, context: &TaskCtx) -> Result<Self::Output, Self::Error> {
        let state = context
            .app()
            .state::<ProbeState>()
            .expect("execution host state");
        let _drop = DropProbe(state.clone());
        state.attempts.lock().unwrap().push(context.attempt());
        state.origins.lock().unwrap().push(context.origin().clone());
        if context.attempt() < self.failures {
            return Err("retry probe".to_owned());
        }
        if self.wait {
            state.gate.acquire().await.unwrap().forget();
        }
        state.finished_ids.lock().unwrap().push(context.id());
        state.finished.fetch_add(1, Ordering::AcqRel);
        Ok((state.host, context.attempt()))
    }
}

pub struct Host {
    pub service: TaskService,
    pub state: Arc<ProbeState>,
    _manager: PluginManager,
}

impl Host {
    pub async fn new(store: Arc<dyn TaskStore>, host: u32) -> Self {
        Self::with_settings(store, host, settings()).await
    }

    pub async fn with_settings(
        store: Arc<dyn TaskStore>,
        host: u32,
        settings: TaskSettings,
    ) -> Self {
        let mut manager = PluginManager::new();
        let state = manager.provide(ProbeState::new(host)).unwrap();
        let service = TaskService::with_storage(settings, manager.app_state(), store)
            .await
            .unwrap();
        service.register_normal::<Probe>().unwrap();
        Self {
            service,
            state,
            _manager: manager,
        }
    }
}

pub fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.storage_lease_duration = Duration::from_millis(1500);
    settings.storage_poll_interval = Some(Duration::from_millis(20));
    settings.control_deadline = Some(Duration::from_millis(400));
    settings
}

pub fn options() -> TaskOptions {
    TaskOptions::new(128).unwrap()
}

/// 读取失败不产生 Task outcome。单次读取超过 `control_deadline` 返回的 `Unavailable` 与等连接超时的 `Overloaded` 按合同重读，持续失败由调用方的总时限暴露。
pub async fn settled<T: TaskSpec>(handle: &TaskHandle<T>) -> TaskResult<T> {
    loop {
        match handle.result().await {
            Err(ResultReadError::Storage(
                TaskStoreError::Unavailable | TaskStoreError::Overloaded,
            )) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            result => return result,
        }
    }
}

/// 存储端到期用公开 API 立即触发后，轮询可观测条件的共享上限；到期按存储时钟判断，不能用本机 sleep 等。
pub const STORAGE_SETTLE: Duration = Duration::from_secs(30);
/// 被测范围之外的租约取大常量，慢库上的提交延迟不会让它到期。
pub const UNTESTED_LEASE: Duration = Duration::from_secs(3600);
/// 等待事件的守护上限，低于 nextest 单用例 60s 的上限。
pub const EVENT_LIMIT: Duration = Duration::from_secs(55);

pub async fn until_async(mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("storage condition settled");
}

pub async fn until(mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
