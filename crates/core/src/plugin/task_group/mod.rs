mod blocking;
mod detach;
#[cfg(test)]
mod detach_tests;
mod finish;
#[cfg(test)]
mod tests;

use blocking::BlockingTaskObservation;
pub use blocking::PluginBlockingTask;
use detach::DetachableObservation;
pub use detach::{PluginDetachable, PluginTaskAborted};

use super::health::{PluginActivation, PluginHealth};
use super::tasks::{
    PLUGIN_FAILURE_CAPACITY, PluginStopToken, bounded_failure, run_service, run_work, task_site,
};
use super::{PluginError, PluginResult};
use parking_lot::Mutex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

/// 进程级 blocking 队列由同一测试进程里的全部用例共用：占满它的用例与其他提交 blocking work 的用例互斥。
#[cfg(test)]
pub(crate) static BLOCKING_QUEUE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const MANAGED_TASK_CAPACITY: usize = 1024;
const TASK_NAME_MAX_BYTES: usize = 256;

#[derive(Clone, Copy)]
enum TaskKind {
    Service,
    Work,
}

enum OwnedTaskKind {
    Async(JoinHandle<()>),
    Blocking(BlockingTaskObservation),
    Detachable(DetachableObservation),
}

struct OwnedTask {
    name: Cow<'static, str>,
    task: Option<OwnedTaskKind>,
}

impl OwnedTask {
    fn asynchronous(name: String, task: JoinHandle<()>) -> Self {
        Self {
            name: Cow::Owned(name),
            task: Some(OwnedTaskKind::Async(task)),
        }
    }

    fn blocking(name: String, task: BlockingTaskObservation) -> Self {
        Self {
            name: Cow::Owned(name),
            task: Some(OwnedTaskKind::Blocking(task)),
        }
    }

    fn detachable(name: Cow<'static, str>, task: DetachableObservation) -> Self {
        Self {
            name,
            task: Some(OwnedTaskKind::Detachable(task)),
        }
    }

    fn is_finished(&self) -> bool {
        match self.task.as_ref() {
            None => true,
            Some(OwnedTaskKind::Async(task)) => task.is_finished(),
            Some(OwnedTaskKind::Blocking(task)) => task.is_finished(),
            Some(OwnedTaskKind::Detachable(task)) => task.is_finished(),
        }
    }

    fn abort(&self) {
        match self.task.as_ref() {
            Some(OwnedTaskKind::Async(task)) => task.abort(),
            Some(OwnedTaskKind::Blocking(task)) => {
                task.cancel_handle().store(true, Ordering::Release);
            }
            Some(OwnedTaskKind::Detachable(task)) => {
                task.cancel();
            }
            None => {}
        }
    }
}

impl Drop for OwnedTask {
    fn drop(&mut self) {
        self.abort();
    }
}

struct TaskState {
    closed: bool,
    tasks: HashMap<u64, OwnedTask>,
    startups: Vec<ServiceStartup>,
    completed: Vec<PluginError>,
    drain_reserve: Option<(f32, std::time::Duration)>,
}

struct ServiceStartup {
    task: String,
    report: oneshot::Receiver<Result<(), String>>,
}

#[derive(Clone)]
pub(crate) struct TaskGroup {
    plugin: &'static str,
    health: PluginHealth,
    activation: PluginActivation,
    stop: watch::Sender<bool>,
    next_id: Arc<AtomicU64>,
    state: Arc<Mutex<TaskState>>,
}

#[derive(Clone)]
pub struct PluginTasks {
    group: TaskGroup,
}

impl PluginTasks {
    /// 登记可协作取消的 async work；每次 poll 必须有界且不得执行 blocking I/O。
    pub fn spawn<F>(&self, name: impl Into<String>, future: F) -> PluginResult
    where
        F: Future<Output = PluginResult> + Send + 'static,
    {
        self.group.spawn_kind(name, future, TaskKind::Work)
    }

    pub fn stop_token(&self) -> PluginStopToken {
        self.group.token()
    }
}

impl TaskGroup {
    pub(crate) fn activation(&self) -> PluginActivation {
        self.activation.clone()
    }

    pub(crate) fn new(
        plugin: &'static str,
        health: PluginHealth,
        activation: PluginActivation,
    ) -> Self {
        let (stop, _) = watch::channel(false);
        Self {
            plugin,
            health,
            activation,
            stop,
            next_id: Arc::new(AtomicU64::new(1)),
            state: Arc::new(Mutex::new(TaskState {
                closed: false,
                tasks: HashMap::new(),
                startups: Vec::new(),
                completed: Vec::new(),
                drain_reserve: None,
            })),
        }
    }

    pub(crate) fn scope(&self) -> PluginTasks {
        PluginTasks {
            group: self.clone(),
        }
    }

    pub(crate) fn token(&self) -> PluginStopToken {
        PluginStopToken {
            receiver: self.stop.subscribe(),
        }
    }

    pub(crate) fn spawn<F>(&self, name: impl Into<String>, future: F) -> PluginResult
    where
        F: Future<Output = PluginResult> + Send + 'static,
    {
        self.spawn_kind(name, future, TaskKind::Service)
    }

    /// spawn 与 spawn_blocking 在取锁前共用的检查。
    fn checked_runtime(&self, name: &str) -> PluginResult<tokio::runtime::Handle> {
        let handle = tokio::runtime::Handle::try_current().map_err(|error| {
            PluginError::message(format!("managed task requires a Tokio runtime: {error}"))
        })?;
        if name.len() > TASK_NAME_MAX_BYTES {
            return Err(PluginError::message(format!(
                "plugin {} managed task name exceeds {TASK_NAME_MAX_BYTES} bytes",
                self.plugin
            )));
        }
        Ok(handle)
    }

    /// 准入必须与登记在同一把锁内完成，否则 request_stop 之后仍可能插入晚到的 task。
    /// 结束的 task 在 finish_task 里自行摘除，tasks 只含在途 task。
    fn admit(&self, state: &TaskState, kind: TaskKind) -> PluginResult {
        if state.closed {
            return Err(PluginError::message(format!(
                "plugin {} is no longer accepting managed tasks",
                self.plugin
            )));
        }
        if matches!(kind, TaskKind::Work)
            && (!self.activation.is_active() || self.health.has_failed())
        {
            return Err(PluginError::message(format!(
                "plugin {} work requires active admission",
                self.plugin
            )));
        }
        if state.tasks.len() >= MANAGED_TASK_CAPACITY {
            return Err(PluginError::Capacity(format!(
                "plugin {} reached its {MANAGED_TASK_CAPACITY} managed task limit",
                self.plugin
            )));
        }
        Ok(())
    }

    fn spawn_kind<F>(&self, name: impl Into<String>, future: F, kind: TaskKind) -> PluginResult
    where
        F: Future<Output = PluginResult> + Send + 'static,
    {
        let name = name.into();
        let handle = self.checked_runtime(&name)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let activation = self.activation.clone();
        let stop = self.token();
        let (startup, report) = match kind {
            TaskKind::Service => {
                let (startup, report) = oneshot::channel();
                (Some(startup), Some(report))
            }
            TaskKind::Work => (None, None),
        };
        let health = self.health.clone();
        let plugin = self.plugin;
        let task_name = name.clone();
        let site = task_site(plugin, &name);
        let weak_state = Arc::downgrade(&self.state);
        let (registered, registration) = oneshot::channel();
        // spawn 会唤醒空闲 worker，放在锁外；准入失败时 registered 随返回丢弃，task 不执行 future 直接退出。
        let task = handle.spawn(async move {
            if registration.await.is_err() {
                return;
            }
            let failure = match startup {
                Some(startup) => run_service(site, activation, stop, startup, future).await,
                None => run_work(site, future).await,
            };
            finish_task(weak_state, id, plugin, task_name.into(), health, failure);
        });
        let mut state = self.state.lock();
        self.admit(&state, kind)?;
        if let Some(report) = report {
            state.startups.push(ServiceStartup {
                task: name.clone(),
                report,
            });
        }
        state.tasks.insert(id, OwnedTask::asynchronous(name, task));
        drop(state);
        let _ = registered.send(());
        Ok(())
    }

    pub(crate) async fn wait_services_started(&self) -> PluginResult {
        let startups = std::mem::take(&mut self.state.lock().startups);
        let mut first_failure = None;
        for startup in startups {
            let failure = match startup.report.await {
                Ok(Ok(())) => None,
                Ok(Err(message)) => Some(message),
                Err(_) => Some("did not reach its first poll".to_string()),
            };
            if first_failure.is_none() {
                first_failure = failure.map(|message| PluginError::TaskFailed {
                    plugin: self.plugin,
                    task: startup.task,
                    message,
                });
            }
        }
        first_failure.map_or(Ok(()), Err)
    }

    pub(crate) fn request_stop(&self) {
        self.state.lock().closed = true;
        // 没有存活 receiver 时 send 不保存值，之后发放的 drain/shutdown token 会读到未取消。
        self.stop.send_replace(true);
    }

    pub(crate) fn abort_all(&self) {
        self.request_stop();
        let tasks = std::mem::take(&mut self.state.lock().tasks);
        drop(tasks);
    }
}

fn finish_task(
    state: Weak<Mutex<TaskState>>,
    id: u64,
    plugin: &'static str,
    task: Cow<'static, str>,
    health: PluginHealth,
    failure: Option<String>,
) {
    let failure = failure.map(bounded_failure);
    if let Some(message) = &failure {
        tracing::error!(
            target: "kxed::plugin",
            plugin,
            task = %task,
            status = "failed",
            error = %message,
            "plugin managed task"
        );
        health.fail(format!("task {task}: {message}"));
    }
    let Some(state) = state.upgrade() else {
        return;
    };
    let mut state = state.lock();
    // 摘下的是正在收尾的自身：清掉句柄再 drop，不对自己 abort。
    if let Some(mut finished) = state.tasks.remove(&id) {
        finished.task = None;
    }
    if let Some(message) = failure {
        if state.completed.len() < PLUGIN_FAILURE_CAPACITY {
            state.completed.push(PluginError::TaskFailed {
                plugin,
                task: task.into_owned(),
                message,
            });
        }
    }
}
