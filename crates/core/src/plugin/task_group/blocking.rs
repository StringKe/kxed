use super::{
    finish_task, OwnedTask, PluginTasks, TaskGroup, MANAGED_TASK_CAPACITY, TASK_NAME_MAX_BYTES,
};
use crate::plugin::tasks::bounded_failure;
use crate::plugin::{PluginError, PluginResult};
use crate::transport::panic_message;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::thread;
use tokio::sync::oneshot;

const BLOCKING_QUEUE_CAPACITY: usize = MANAGED_TASK_CAPACITY;
const MAX_BLOCKING_WORKERS: usize = 32;

type BlockingJob = Box<dyn FnOnce() + Send + 'static>;

struct ProcessBlockingPool {
    sender: SyncSender<BlockingJob>,
}

static BLOCKING_POOL: OnceLock<ProcessBlockingPool> = OnceLock::new();
static BLOCKING_POOL_INIT: Mutex<()> = Mutex::new(());

pub(super) struct BlockingTaskObservation {
    completion: oneshot::Receiver<()>,
    cancelled: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
}

impl BlockingTaskObservation {
    pub(super) fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    pub(super) fn cancel_handle(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }

    pub(super) async fn join(&mut self) -> Result<(), String> {
        (&mut self.completion)
            .await
            .map_err(|_| "blocking task observation ended unexpectedly".to_string())
    }
}

#[must_use = "a blocking result must be awaited or explicitly dropped"]
pub struct PluginBlockingTask<T> {
    result: oneshot::Receiver<PluginResult<T>>,
    plugin: &'static str,
    task: String,
}

impl<T> Future for PluginBlockingTask<T> {
    type Output = PluginResult<T>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.result).poll(context).map(|result| {
            result.unwrap_or_else(|_| {
                Err(PluginError::TaskFailed {
                    plugin: self.plugin,
                    task: self.task.clone(),
                    message: "managed blocking task ended without a result".to_string(),
                })
            })
        })
    }
}

impl PluginTasks {
    /// 在 process-scoped 有界 worker 上登记短时 blocking work。
    /// operation 必须自带硬上限且不能依赖 shutdown hook；开始执行后 Rust 无法抢占。
    /// deadline 取消排队 work；运行中 work 可能越过 Plugin shutdown 并继续占用 worker。
    pub fn spawn_blocking<F, T>(
        &self,
        name: impl Into<String>,
        operation: F,
    ) -> PluginResult<PluginBlockingTask<T>>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        self.group.spawn_blocking(name.into(), operation)
    }
}

impl TaskGroup {
    fn spawn_blocking<F, T>(
        &self,
        name: String,
        operation: F,
    ) -> PluginResult<PluginBlockingTask<T>>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        tokio::runtime::Handle::try_current().map_err(|error| {
            PluginError::message(format!("managed task requires a Tokio runtime: {error}"))
        })?;
        if name.len() > TASK_NAME_MAX_BYTES {
            return Err(PluginError::message(format!(
                "plugin {} managed task name exceeds {TASK_NAME_MAX_BYTES} bytes",
                self.plugin
            )));
        }
        // closed 检查与 submit 必须在同一把锁内，但线程池首次创建会 spawn 至多 32 个 OS 线程，
        // 放进临界区会让同一 plugin 的其他 spawn 与 job 回调的 finish_task 一起阻塞在 tokio worker 上。
        let pool = blocking_pool()?;
        let mut state = self.state.lock();
        state.tasks.retain(|_, task| !task.is_finished());
        if state.closed {
            return Err(PluginError::message(format!(
                "plugin {} is no longer accepting managed tasks",
                self.plugin
            )));
        }
        if !self.activation.is_active() || self.health.has_failed() {
            return Err(PluginError::message(format!(
                "plugin {} work requires active admission",
                self.plugin
            )));
        }
        if state.tasks.len() >= MANAGED_TASK_CAPACITY {
            return Err(PluginError::message(format!(
                "plugin {} reached its {MANAGED_TASK_CAPACITY} managed task limit",
                self.plugin
            )));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let plugin = self.plugin;
        let task_name = name.clone();
        let result_task = name.clone();
        let health = self.health.clone();
        let weak_state = Arc::downgrade(&self.state);
        let (result_tx, result) = oneshot::channel();
        let (completion_tx, completion) = oneshot::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        let finished = Arc::new(AtomicBool::new(false));
        let worker_finished = finished.clone();
        let job = Box::new(move || {
            if worker_cancelled.load(Ordering::Acquire) {
                let _ = result_tx.send(Err(PluginError::TaskFailed {
                    plugin,
                    task: task_name,
                    message: "cancelled before execution".to_string(),
                }));
                worker_finished.store(true, Ordering::Release);
                let _ = completion_tx.send(());
                return;
            }
            let output = catch_unwind(AssertUnwindSafe(operation)).map_err(|payload| {
                bounded_failure(format!("panicked: {}", panic_message(payload.as_ref())))
            });
            let failure = output.as_ref().err().cloned();
            finish_task(weak_state, plugin, task_name.clone(), health, failure);
            let output = output.map_err(|message| PluginError::TaskFailed {
                plugin,
                task: task_name,
                message,
            });
            let _ = result_tx.send(output);
            worker_finished.store(true, Ordering::Release);
            let _ = completion_tx.send(());
        });
        pool.submit(job)?;
        state.tasks.insert(
            id,
            OwnedTask::blocking(
                name,
                BlockingTaskObservation {
                    completion,
                    cancelled,
                    finished,
                },
            ),
        );
        Ok(PluginBlockingTask {
            result,
            plugin,
            task: result_task,
        })
    }
}

impl ProcessBlockingPool {
    fn new() -> Result<Self, String> {
        let (sender, receiver) = sync_channel(BLOCKING_QUEUE_CAPACITY);
        let receiver = Arc::new(Mutex::new(receiver));
        let workers = thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, MAX_BLOCKING_WORKERS);
        for index in 0..workers {
            let receiver = receiver.clone();
            thread::Builder::new()
                .name(format!("kxed-blocking-{index}"))
                .spawn(move || run_worker(receiver))
                .map_err(|error| format!("failed to start blocking worker: {error}"))?;
        }
        Ok(Self { sender })
    }

    fn submit(&self, job: BlockingJob) -> PluginResult {
        self.sender.try_send(job).map_err(|error| match error {
            TrySendError::Full(_) => PluginError::message(format!(
                "blocking executor reached its {BLOCKING_QUEUE_CAPACITY} queued task limit"
            )),
            TrySendError::Disconnected(_) => {
                PluginError::message("blocking executor is unavailable")
            }
        })
    }
}

// worker 线程创建失败通常是瞬时资源耗尽，失败结果不写入 OnceLock，进程后续调用仍可重试。
fn blocking_pool() -> PluginResult<&'static ProcessBlockingPool> {
    if let Some(pool) = BLOCKING_POOL.get() {
        return Ok(pool);
    }
    let _init = BLOCKING_POOL_INIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(pool) = BLOCKING_POOL.get() {
        return Ok(pool);
    }
    let pool = ProcessBlockingPool::new().map_err(PluginError::message)?;
    Ok(BLOCKING_POOL.get_or_init(|| pool))
}

fn run_worker(receiver: Arc<Mutex<Receiver<BlockingJob>>>) {
    loop {
        let job = receiver
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recv();
        let Ok(job) = job else {
            return;
        };
        if catch_unwind(AssertUnwindSafe(job)).is_err() {
            tracing::error!(
                target: "kxed::plugin",
                category = "blocking-worker",
                status = "panicked",
                "managed blocking worker recovered from a task wrapper panic"
            );
        }
    }
}
