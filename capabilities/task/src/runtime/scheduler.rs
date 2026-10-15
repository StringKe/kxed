use super::RuntimeShared;
use kxed_core::audit::{within_actor, Actor};
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(crate) fn run_scheduler(shared: Arc<RuntimeShared>) -> impl Future<Output = ()> + Send {
    // guard 在 spawn 前创建，未首次 poll 就被取消也必须发布 owner 退出。
    let exit = SchedulerExit(shared.clone());
    within_actor(Actor::scheduler(), async move {
        let _exit = exit;
        super::janitor::spawn_janitor(&shared);
        super::engine::run_scheduler(shared).await;
    })
}

struct SchedulerExit(Arc<RuntimeShared>);

impl Drop for SchedulerExit {
    fn drop(&mut self) {
        let shared = &self.0;
        let _admission = shared
            .admission
            .write()
            .unwrap_or_else(|error| error.into_inner());
        shared.external_open.store(false, Ordering::Release);
        shared.stopping.store(true, Ordering::Release);
        shared.lease_stop.cancel();
        shared.cron.close();
        shared.remote_tasks.abort_and_close();
        // 非 `shutdown_for` 发起的退出说明 owner 自己死了：队列与 running 里的
        // Entry 再没有维护者，就地落 `Lost`，否则 `result()` 永远挂着，
        // result permit、幂等 retention 与 cron occurrence 槽位也不会回收。
        if !shared.shutdown_requested.load(Ordering::Acquire) {
            shared.owner_failed.store(true, Ordering::Release);
            shared.lose_all();
        }
        shared.done.store(true, Ordering::Release);
        shared.done_notify.notify_waiters();
        shared.idle.notify_waiters();
    }
}
