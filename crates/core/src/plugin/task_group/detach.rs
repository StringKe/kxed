use super::{OwnedTask, PluginTasks, TaskGroup, TaskKind, TaskState, finish_task};
use crate::plugin::PluginResult;
use crate::plugin::health::PluginHealth;
use crate::plugin::tasks::{bounded_failure, panicked, task_site};
use crate::transport::catch_handler_panic;
use futures_util::task::AtomicWaker;
use parking_lot::Mutex;
use std::borrow::Cow;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::task::{Context, Poll, ready};
use tokio::sync::Notify;
use tokio::task::AbortHandle;

#[derive(Default)]
struct Shared {
    finished: AtomicBool,
    cancelled: AtomicBool,
    done: Notify,
    caller: AtomicWaker,
    detached: Mutex<Option<AbortHandle>>,
}

/// task group 在收尾期限到达时中止了这项 work，未完成的部分已被丢弃。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginTaskAborted;

pub(super) struct DetachableObservation(Arc<Shared>);

impl DetachableObservation {
    pub(super) fn is_finished(&self) -> bool {
        self.0.finished.load(Ordering::Acquire)
    }

    pub(super) fn observer(&self) -> Self {
        Self(self.0.clone())
    }

    /// 还在调用方里执行的部分在下一次 poll 中止并回 `PluginTaskAborted`，已转交的直接 abort；返回是否已转交。
    pub(super) fn cancel(&self) -> bool {
        self.0.cancelled.store(true, Ordering::Release);
        self.0.caller.wake();
        let detached = self.0.detached.lock();
        if let Some(task) = detached.as_ref() {
            task.abort();
        }
        detached.is_some()
    }

    pub(super) fn joined(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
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
    polling: bool,
    completion: Option<Completion>,
    group: Weak<Mutex<TaskState>>,
    handle: tokio::runtime::Handle,
    id: u64,
    plugin: &'static str,
    name: Cow<'static, str>,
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
    type Output = Result<T, PluginTaskAborted>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Some(completion) = &this.completion {
            completion.0.caller.register(context.waker());
            if completion.0.cancelled.load(Ordering::Acquire) {
                this.future = None;
                this.release(None);
                return Poll::Ready(Err(PluginTaskAborted));
            }
        }
        let future = this
            .future
            .as_mut()
            .expect("detachable task polled after completion");
        this.polling = true;
        let output = future.as_mut().poll(context);
        this.polling = false;
        let output = ready!(output);
        this.future = None;
        this.release(None);
        Poll::Ready(Ok(output))
    }
}

impl<T: Send + 'static> Drop for PluginDetachable<T> {
    fn drop(&mut self) {
        let Some(future) = self.future.take() else {
            return;
        };
        // 自己的 poll 中途 panic 时 polling 仍为 true，这个 future 不能再续跑。
        if self.polling {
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
        let task = self.handle.spawn(Handover {
            future: Box::pin(async move {
                let failure = catch_handler_panic(task_site(plugin, &name), future)
                    .await
                    .err()
                    .map(|caught| bounded_failure(panicked(&caught)));
                finish_task(group, id, plugin, name, health, failure);
            }),
            _completion: completion,
        });
        *detached = Some(task.abort_handle());
    }
}

/// 字段按声明顺序析构：被 abort 时 future 先析构，`joined()` 返回时它已不在。
struct Handover {
    future: Pin<Box<dyn Future<Output = ()> + Send>>,
    _completion: Completion,
}

impl Future for Handover {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        self.future.as_mut().poll(context)
    }
}

impl PluginTasks {
    /// 登记一个在调用方 task 里执行的 work，准入与 `spawn` 相同。调用方 await 到结束时没有额外 task；
    /// 中途丢弃时剩余部分在本组的 task 里跑完，drain 与 shutdown 照常等待它。
    /// 静态名不分配，每条命令一次的热路径用字面量。
    pub fn detachable<F>(
        &self,
        name: impl Into<Cow<'static, str>>,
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
    fn detachable<F>(
        &self,
        name: Cow<'static, str>,
        future: F,
    ) -> PluginResult<PluginDetachable<F::Output>>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = self.checked_runtime(&name)?;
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
            polling: false,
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
