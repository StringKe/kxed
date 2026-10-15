use super::RuntimeShared;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// owner 故障后接管结果 TTL 的后台任务。scheduler 活着时 engine 每轮自己调
/// `expire_results`，janitor 只是挂着等 owner 退出，两者不会同时回收同一条结果。
pub(crate) struct Janitor {
    stop: AtomicBool,
    notify: Notify,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl Janitor {
    pub(super) fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            notify: Notify::new(),
            handle: Mutex::new(None),
        }
    }

    fn take(&self) -> Option<JoinHandle<()>> {
        self.handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    /// 请求退出并唤醒当前的等待，把 handle 交给调用者自己决定 join 还是 abort。
    pub(crate) fn request_stop(&self) -> Option<JoinHandle<()>> {
        self.stop.store(true, Ordering::Release);
        self.notify.notify_waiters();
        self.take()
    }

    pub(crate) fn abort(&self) {
        if let Some(handle) = self.take() {
            handle.abort();
        }
    }
}

/// 在 scheduler 的 async body 首次 poll 时安装：只有真正被调度起来的 owner
/// 才需要接管者，未被 poll 就随运行时销毁的 scheduler 不该留下后台任务。
pub(super) fn spawn_janitor(shared: &Arc<RuntimeShared>) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let handle = runtime.spawn(kxed_core::audit::within_actor(
        kxed_core::audit::Actor::janitor(),
        run(shared.clone()),
    ));
    *shared
        .janitor
        .handle
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(handle);
}

async fn run(shared: Arc<RuntimeShared>) {
    if !wait_owner_exit(&shared).await {
        return;
    }
    // 正常停止路径上 engine 已经 `expire_all`，没有留给 janitor 的台账。
    if !shared.owner_failed.load(Ordering::Acquire) {
        return;
    }
    loop {
        let notified = shared.janitor.notify.notified();
        tokio::pin!(notified);
        // `notify_waiters` 只唤醒已经入队的 waiter，enable 之后才算入队：
        // 先 enable 再读 flag，多线程 runtime 下才不会丢掉停止唤醒。
        notified.as_mut().enable();
        if shared.janitor.stop.load(Ordering::Acquire) {
            return;
        }
        shared.expire_results(Instant::now());
        match next_expiry(&shared) {
            Some(at) => {
                tokio::select! {
                    () = notified.as_mut() => {}
                    () = tokio::time::sleep_until(at) => {}
                }
            }
            None => notified.as_mut().await,
        }
    }
}

async fn wait_owner_exit(shared: &Arc<RuntimeShared>) -> bool {
    loop {
        let done = shared.done_notify.notified();
        let stopped = shared.janitor.notify.notified();
        tokio::pin!(done, stopped);
        done.as_mut().enable();
        stopped.as_mut().enable();
        if shared.done.load(Ordering::Acquire) {
            return true;
        }
        if shared.janitor.stop.load(Ordering::Acquire) {
            return false;
        }
        tokio::select! {
            () = done.as_mut() => {}
            () = stopped.as_mut() => {}
        }
    }
}

fn next_expiry(shared: &RuntimeShared) -> Option<Instant> {
    shared
        .ledger
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .next_expiry()
}
