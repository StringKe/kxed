use kxed_core::plugin::PluginManager;
use kxed_task::storage::TaskStore;
use kxed_task::{
    NormalTask, TaskContext, TaskFuture, TaskMode, TaskOptions, TaskService, TaskSettings, TaskSpec,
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
    const KIND: u16 = 44_301;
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
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move {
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
            state.finished.fetch_add(1, Ordering::AcqRel);
            Ok((state.host, context.attempt()))
        })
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
    settings.storage_poll_interval = Duration::from_millis(20);
    settings.control_deadline = Duration::from_millis(400);
    settings
}

pub fn options() -> TaskOptions {
    TaskOptions::new(128).unwrap()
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
