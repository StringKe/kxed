use kxed_core::plugin::{
    Plugin, PluginActivation, PluginDependencies, PluginDrain, PluginManager, PluginResult,
    PluginStart,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

struct Pool {
    released: Arc<AtomicBool>,
}

impl Plugin for Pool {
    async fn start(&mut self, ctx: PluginStart) -> PluginResult {
        let stop = ctx.stop_token();
        let released = self.released.clone();
        ctx.spawn("pool", async move {
            stop.cancelled().await;
            released.store(true, Ordering::Release);
            Ok(())
        })?;
        Ok(())
    }
}

struct Consumer {
    released: Arc<AtomicBool>,
    pool_during_drain: Arc<AtomicBool>,
    drained: Arc<Notify>,
}

impl Plugin for Consumer {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<Pool>();
    }

    async fn drain(&mut self, _ctx: PluginDrain) -> PluginResult {
        let available = !self.released.load(Ordering::Acquire);
        self.pool_during_drain.store(available, Ordering::Release);
        self.drained.notify_one();
        Ok(())
    }
}

/// Drop 在 runtime 内转入后台 shutdown，被依赖方的 service 必须活到依赖方 drain 之后。
#[tokio::test]
async fn dropping_a_running_manager_drains_dependents_before_stopping_their_dependencies() {
    let released = Arc::new(AtomicBool::new(false));
    let pool_during_drain = Arc::new(AtomicBool::new(false));
    let drained = Arc::new(Notify::new());
    let mut manager = PluginManager::new();
    manager
        .register(Pool {
            released: released.clone(),
        })
        .unwrap();
    manager
        .register(Consumer {
            released: released.clone(),
            pool_during_drain: pool_during_drain.clone(),
            drained: drained.clone(),
        })
        .unwrap();
    manager.boot().await.unwrap();
    drop(manager);
    tokio::time::timeout(Duration::from_secs(5), drained.notified())
        .await
        .expect("background shutdown never drained the dependent plugin");
    assert!(
        pool_during_drain.load(Ordering::Acquire),
        "the dependency's service stopped before its dependent drained"
    );
}

struct ActivationProbe(Arc<Mutex<Option<PluginActivation>>>);

impl Plugin for ActivationProbe {
    async fn start(&mut self, ctx: PluginStart) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.activation());
        Ok(())
    }
}

#[tokio::test]
async fn an_emergency_stop_closes_admission_and_activation() {
    let slot = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.register(ActivationProbe(slot.clone())).unwrap();
    manager.boot().await.unwrap();
    let readiness = manager.readiness();
    let activation = slot.lock().unwrap().take().unwrap();
    assert!(readiness.is_ready() && activation.is_active());
    manager.disarm_drop_spawn();
    drop(manager);
    assert!(
        !readiness.is_ready(),
        "admission stayed open after an emergency stop"
    );
    assert!(
        !activation.is_active(),
        "activation stayed active after an emergency stop"
    );
    assert!(!activation.activated().await);
}
