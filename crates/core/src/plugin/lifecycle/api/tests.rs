use super::*;
use crate::plugin::{
    PluginBuild, PluginDrain, PluginFuture, PluginShutdown, PluginStart, PluginTasks,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

fn record(log: &Arc<Mutex<Vec<&'static str>>>, event: &'static str) {
    log.lock().unwrap().push(event);
}

struct First(Arc<Mutex<Vec<&'static str>>>);

impl Plugin for First {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        record(&self.0, "first.build");
        ctx.provide(41_u8)?;
        Ok(())
    }

    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "first.start");
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, _ctx: crate::plugin::PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "first.ready");
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "first.drain");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "first.shutdown");
            Ok(())
        })
    }
}

struct Second(Arc<Mutex<Vec<&'static str>>>);

impl Plugin for Second {
    fn dependencies(&self, dependencies: &mut crate::plugin::PluginDependencies) {
        dependencies.require::<First>();
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        record(&self.0, "second.build");
        Ok(())
    }

    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "second.start");
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, _ctx: crate::plugin::PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "second.ready");
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "second.drain");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "second.shutdown");
            Ok(())
        })
    }
}

#[tokio::test]
async fn lifecycle_respects_dependency_order_and_reverse_cleanup() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let slot = Arc::new(tokio::sync::Mutex::new(()));
    let mut manager = PluginManager::new();
    manager
        .hold_app_guard(slot.clone().lock_owned().await)
        .unwrap();
    manager.register(Second(log.clone())).unwrap();
    manager.register(First(log.clone())).unwrap();
    manager.boot().await.unwrap();
    manager.shutdown().await.unwrap();
    assert!(slot.try_lock().is_ok());
    assert_eq!(
        *log.lock().unwrap(),
        [
            "first.build",
            "second.build",
            "first.start",
            "second.start",
            "first.ready",
            "second.ready",
            "second.drain",
            "first.drain",
            "second.shutdown",
            "first.shutdown",
        ]
    );
}

struct StartFailure;

impl Plugin for StartFailure {
    fn dependencies(&self, dependencies: &mut crate::plugin::PluginDependencies) {
        dependencies.require::<First>();
    }

    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async { Err("start failed".into()) })
    }
}

#[tokio::test]
async fn failed_start_rolls_back_but_keeps_the_app_guard_for_the_caller() {
    let slot = Arc::new(tokio::sync::Mutex::new(()));
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager
        .hold_app_guard(slot.clone().lock_owned().await)
        .unwrap();
    manager.register(First(log.clone())).unwrap();
    manager.register(StartFailure).unwrap();
    assert!(manager
        .boot()
        .await
        .unwrap_err()
        .to_string()
        .contains("start failed"));
    assert!(manager.app_state().get::<u8>().is_none());
    assert!(slot.try_lock().is_err());
    drop(manager.take_app_guard());
    assert!(slot.try_lock().is_ok());
    assert_eq!(
        manager.lifecycle().phase(),
        crate::plugin::LifecyclePhase::Failed
    );
    assert_eq!(
        *log.lock().unwrap(),
        [
            "first.build",
            "first.start",
            "first.drain",
            "first.shutdown"
        ]
    );
}

struct SlowDrain(Arc<AtomicBool>);

impl Plugin for SlowDrain {
    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            self.0.store(true, Ordering::Release);
            Ok(())
        })
    }
}

#[tokio::test]
async fn only_internal_cleanup_metadata_escapes_the_deadline() {
    let normal_done = Arc::new(AtomicBool::new(false));
    let mut normal = PluginManager::new();
    normal.register(SlowDrain(normal_done.clone())).unwrap();
    normal.boot().await.unwrap();
    normal.set_shutdown_timeout(Duration::ZERO);
    assert!(normal.shutdown().await.is_err());
    assert!(!normal_done.load(Ordering::Acquire));

    let barrier_done = Arc::new(AtomicBool::new(false));
    let mut barrier = PluginManager::new();
    barrier
        .register_with_cleanup(SlowDrain(barrier_done.clone()), CleanupBarrier::Drain)
        .unwrap();
    barrier.boot().await.unwrap();
    barrier.set_shutdown_timeout(Duration::ZERO);
    barrier.shutdown().await.unwrap();
    assert!(barrier_done.load(Ordering::Acquire));
}

struct OwnedService {
    stopped: Arc<AtomicBool>,
    entered: Option<tokio::sync::oneshot::Sender<()>>,
}

struct DropSignal(Arc<AtomicBool>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Plugin for OwnedService {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        let entered = self.entered.take().unwrap();
        Box::pin(async move {
            let signal = DropSignal(self.stopped.clone());
            ctx.spawn("owned", async move {
                tokio::task::yield_now().await;
                let _ = entered.send(());
                let _signal = signal;
                std::future::pending::<()>().await;
                Ok(())
            })?;
            Ok(())
        })
    }
}

#[tokio::test]
async fn manager_stops_and_joins_plugin_owned_services() {
    let stopped = Arc::new(AtomicBool::new(false));
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let mut manager = PluginManager::new();
    manager
        .register(OwnedService {
            stopped: stopped.clone(),
            entered: Some(entered_tx),
        })
        .unwrap();
    manager.boot().await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), entered_rx)
        .await
        .unwrap()
        .unwrap();
    manager.set_shutdown_timeout(Duration::from_millis(5));
    let shutdown = tokio::time::timeout(Duration::from_millis(100), manager.shutdown())
        .await
        .expect("async abort and join must finish after the deadline");
    assert!(shutdown.is_err());
    assert!(stopped.load(Ordering::Acquire));
}

struct BlockingScope;

impl Plugin for BlockingScope {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(ctx.tasks()?)?;
            Ok(())
        })
    }
}

#[tokio::test]
async fn blocking_shutdown_returns_at_deadline_after_caller_drops_result() {
    let mut manager = PluginManager::new();
    manager.register(BlockingScope).unwrap();
    manager.boot().await.unwrap();
    let tasks = manager.app_state().require::<PluginTasks>().unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let (completed_tx, completed_rx) = std::sync::mpsc::sync_channel(1);
    let completed = Arc::new(AtomicBool::new(false));
    let completed_work = completed.clone();
    let work = tasks
        .spawn_blocking("owned-blocking", move || {
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            completed_work.store(true, Ordering::Release);
            completed_tx.send(()).unwrap();
        })
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    drop(work);

    manager.set_shutdown_timeout(Duration::from_millis(5));
    let shutdown = tokio::time::timeout(Duration::from_millis(100), manager.shutdown())
        .await
        .expect("shutdown must return after its task deadline");
    assert!(shutdown.is_err());
    assert!(!completed.load(Ordering::Acquire));
    release_tx.send(()).unwrap();
    completed_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(completed.load(Ordering::Acquire));
}

#[tokio::test]
async fn blocking_work_respects_shared_capacity_and_closed_scope() {
    let mut manager = PluginManager::new();
    manager.register(BlockingScope).unwrap();
    manager.boot().await.unwrap();
    let tasks = manager.app_state().require::<PluginTasks>().unwrap();
    for id in 0..1024 {
        tasks
            .spawn(format!("held-{id}"), async {
                std::future::pending::<PluginResult>().await
            })
            .unwrap();
    }
    let ran = Arc::new(AtomicBool::new(false));
    let ran_at_capacity = ran.clone();
    assert!(tasks
        .spawn_blocking("capacity-reject", move || {
            ran_at_capacity.store(true, Ordering::Release);
        })
        .is_err());
    assert!(!ran.load(Ordering::Acquire));

    manager.set_shutdown_timeout(Duration::ZERO);
    assert!(manager.shutdown().await.is_err());
    let ran_after_close = ran.clone();
    assert!(tasks
        .spawn_blocking("closed-reject", move || {
            ran_after_close.store(true, Ordering::Release);
        })
        .is_err());
    assert!(!ran.load(Ordering::Acquire));
}
