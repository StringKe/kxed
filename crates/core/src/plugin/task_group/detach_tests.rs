use super::PluginTaskAborted;
use crate::plugin::{Plugin, PluginError, PluginFuture, PluginManager, PluginStart, PluginTasks};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct Scope;

impl Plugin for Scope {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(ctx.tasks()?)?;
            Ok(())
        })
    }
}

async fn scoped(timeout: Duration) -> (PluginManager, Arc<PluginTasks>) {
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(timeout);
    manager.register(Scope).unwrap();
    manager.boot().await.unwrap();
    let tasks = manager.app_state().require::<PluginTasks>().unwrap();
    (manager, tasks)
}

/// 收尾期限到达时调用方仍在执行的 work 被中止，调用方拿到 `PluginTaskAborted` 而不是一直挂着。
#[tokio::test]
async fn shutdown_aborts_work_still_running_in_its_caller() {
    let (mut manager, tasks) = scoped(Duration::from_millis(100)).await;
    let work = tasks
        .detachable("stuck", std::future::pending::<()>())
        .unwrap();
    let caller = tokio::spawn(work);
    tokio::task::yield_now().await;
    let _ = manager.shutdown().await;
    let outcome = tokio::time::timeout(Duration::from_secs(5), caller)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, Err(PluginTaskAborted));
}

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// 已转交 task group 的 work 在收尾期限到达时被 abort，finish 返回前它的 future 已经析构。
#[tokio::test(start_paused = true)]
async fn finish_joins_handed_over_work_it_aborts_at_the_deadline() {
    let (_manager, tasks) = scoped(Duration::from_secs(5)).await;
    let dropped = Arc::new(AtomicBool::new(false));
    let flag = DropFlag(dropped.clone());
    let mut work = tasks
        .detachable("handed-over", async move {
            let _flag = flag;
            std::future::pending::<()>().await
        })
        .unwrap();
    assert!(futures_util::poll!(&mut work).is_pending());
    drop(work);
    let errors = tasks.group.finish(Duration::from_millis(100)).await;
    assert!(dropped.load(Ordering::Acquire));
    assert!(matches!(
        errors.as_slice(),
        [PluginError::TaskTimeout { .. }]
    ));
}

/// 同一 task 里另一个分支 panic 时，未完成的 work 仍转交 task group 跑完。
#[tokio::test]
async fn a_sibling_panic_still_hands_the_unfinished_work_over() {
    let (_manager, tasks) = scoped(Duration::from_secs(5)).await;
    let (open, gate) = tokio::sync::oneshot::channel::<()>();
    let finished = Arc::new(AtomicBool::new(false));
    let marker = finished.clone();
    let work = tasks
        .detachable("held", async move {
            let _ = gate.await;
            marker.store(true, Ordering::Release);
        })
        .unwrap();
    let joined = async move {
        let sibling = async {
            tokio::task::yield_now().await;
            panic!("sibling branch failed");
        };
        futures_util::join!(work, sibling)
    };
    assert!(AssertUnwindSafe(joined).catch_unwind().await.is_err());
    open.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !finished.load(Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
