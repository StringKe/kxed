use super::{finish_task, OwnedTask, PluginTasks, TaskGroup, TaskKind, TaskState};
use crate::plugin::health::PluginHealth;
use crate::plugin::tasks::{bounded_failure, panicked};
use crate::plugin::PluginResult;
use crate::transport::catch_handler_panic;
use parking_lot::Mutex;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::task::{ready, Context, Poll};
use tokio::sync::Notify;
use tokio::task::AbortHandle;

#[derive(Default)]
struct Shared {
    finished: AtomicBool,
    cancelled: AtomicBool,
    done: Notify,
    detached: Mutex<Option<AbortHandle>>,
}

pub(super) struct DetachableObservation(Arc<Shared>);

impl DetachableObservation {
    pub(super) fn is_finished(&self) -> bool {
        self.0.finished.load(Ordering::Acquire)
    }

    pub(super) fn observer(&self) -> Self {
        Self(self.0.clone())
    }

    /// 还在调用方里执行的部分无法抢占，只能阻止它被转交；已转交的直接 abort。
    pub(super) fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        if let Some(task) = self.0.detached.lock().as_ref() {
            task.abort();
        }
    }

    pub(super) fn joined(&self) -> impl Future<Output = ()> + Send + 'static {
        let shared = self.0.clone();
        async move {
            loop {
                let done = shared.done.notified();
                tokio::pin!(done);
                done.as_mut().enable();
                if shared.finished.load(Ordering::Acquire) {
                    return;
                }
                done.await;
            }
        }
    }
}

/// future 完成或被丢弃时置位，覆盖调用方执行完、转交后跑完与被 abort 三种结局。
struct Completion(Arc<Shared>);

impl Drop for Completion {
    fn drop(&mut self) {
        self.0.finished.store(true, Ordering::Release);
        self.0.done.notify_waiters();
    }
}

/// 在调用方 task 里执行的已登记 work：调用方完成前丢弃它时，剩余部分转交 task group 执行到结束。
#[must_use = "a detachable task does nothing unless awaited"]
pub struct PluginDetachable<T: Send + 'static> {
    future: Option<Pin<Box<dyn Future<Output = T> + Send>>>,
    completion: Option<Completion>,
    group: Weak<Mutex<TaskState>>,
    handle: tokio::runtime::Handle,
    id: u64,
    plugin: &'static str,
    name: String,
    health: PluginHealth,
}

impl<T: Send + 'static> PluginDetachable<T> {
    fn release(&mut self, failure: Option<String>) {
        let name = std::mem::take(&mut self.name);
        finish_task(
            self.group.clone(),
            self.id,
            self.plugin,
            name,
            self.health.clone(),
            failure,
        );
        self.completion = None;
    }
}

impl<T: Send + 'static> Future for PluginDetachable<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<T> {
        let this = self.get_mut();
        let future = this
            .future
            .as_mut()
            .expect("detachable task polled after completion");
        let output = ready!(future.as_mut().poll(context));
        this.future = None;
        this.release(None);
        Poll::Ready(output)
    }
}

impl<T: Send + 'static> Drop for PluginDetachable<T> {
    fn drop(&mut self) {
        let Some(future) = self.future.take() else {
            return;
        };
        // poll 中 panic 后的 future 不能再续跑；panic 由调用方的栈接着传播。
        if std::thread::panicking() {
            self.release(None);
            return;
        }
        let Some(completion) = self.completion.take() else {
            return;
        };
        let shared = completion.0.clone();
        let mut detached = shared.detached.lock();
        if shared.cancelled.load(Ordering::Acquire) {
            return;
        }
        let group = self.group.clone();
        let (id, plugin, health) = (self.id, self.plugin, self.health.clone());
        let name = std::mem::take(&mut self.name);
        let task = self.handle.spawn(async move {
            let _completion = completion;
            let failure = catch_handler_panic(future)
                .await
                .err()
                .map(|caught| bounded_failure(panicked(&caught)));
            finish_task(group, id, plugin, name, health, failure);
        });
        *detached = Some(task.abort_handle());
    }
}

impl PluginTasks {
    /// 登记一个在调用方 task 里执行的 work，准入与 `spawn` 相同。调用方 await 到结束时没有额外 task；
    /// 中途丢弃时剩余部分在本组的 task 里跑完，drain 与 shutdown 照常等待它。
    pub fn detachable<F>(
        &self,
        name: impl Into<String>,
        future: F,
    ) -> PluginResult<PluginDetachable<F::Output>>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.group.detachable(name.into(), future)
    }
}

impl TaskGroup {
    fn detachable<F>(&self, name: String, future: F) -> PluginResult<PluginDetachable<F::Output>>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = self.runtime_for(&name)?;
        let shared = Arc::new(Shared::default());
        let mut state = self.state.lock();
        self.admit(&state, TaskKind::Work)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        state.tasks.insert(
            id,
            OwnedTask::detachable(name.clone(), DetachableObservation(shared.clone())),
        );
        drop(state);
        Ok(PluginDetachable {
            future: Some(Box::pin(future)),
            completion: Some(Completion(shared)),
            group: Arc::downgrade(&self.state),
            handle,
            id,
            plugin: self.plugin,
            name,
            health: self.health.clone(),
        })
    }
}
