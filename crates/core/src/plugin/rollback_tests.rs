use super::{
    LifecyclePhase, Plugin, PluginBuild, PluginDependencies, PluginDrain, PluginFuture,
    PluginManager, PluginReady, PluginShutdown, PluginStart,
};
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<&'static str>>>;

fn record(log: &Log, event: &'static str) {
    log.lock().unwrap().push(event);
}

struct ReadyBase(Log);

impl Plugin for ReadyBase {
    fn build(&mut self, ctx: &mut PluginBuild) -> super::PluginResult {
        ctx.provide(73_u16)?;
        Ok(())
    }

    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "base.start");
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, _ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "base.ready");
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "base.drain");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "base.shutdown");
            Ok(())
        })
    }
}

struct ReadyFailure(Log);

impl Plugin for ReadyFailure {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<ReadyBase>();
    }

    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "failure.start");
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, _ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "failure.ready");
            Err("ready failed".into())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "failure.drain");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "failure.shutdown");
            Ok(())
        })
    }
}

#[tokio::test]
async fn ready_failure_rolls_back_every_started_plugin_in_reverse_order() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager.register(ReadyFailure(log.clone())).unwrap();
    manager.register(ReadyBase(log.clone())).unwrap();

    let error = manager.boot().await.unwrap_err();

    assert!(error.to_string().contains("ready failed"));
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Failed);
    assert!(manager.app_state().get::<u16>().is_none());
    assert_eq!(
        *log.lock().unwrap(),
        [
            "base.start",
            "failure.start",
            "base.ready",
            "failure.ready",
            "failure.drain",
            "base.drain",
            "failure.shutdown",
            "base.shutdown",
        ]
    );
}

struct StartupTaskFailure(Log);

impl Plugin for StartupTaskFailure {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "task.start");
            ctx.spawn("startup-failure", async { Err("service failed".into()) })
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "task.drain");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            record(&self.0, "task.shutdown");
            Ok(())
        })
    }
}

#[tokio::test]
async fn startup_task_failure_enters_the_same_rollback_path() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager.register(StartupTaskFailure(log.clone())).unwrap();

    let error = manager.boot().await.unwrap_err();

    assert!(error.to_string().contains("service failed"));
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Failed);
    assert_eq!(
        *log.lock().unwrap(),
        ["task.start", "task.drain", "task.shutdown"]
    );
}

struct FlappingHealth {
    stop: Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl FlappingHealth {
    fn new() -> Self {
        Self {
            stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            worker: None,
        }
    }

    fn stop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Plugin for FlappingHealth {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let health = ctx.health();
            let stop = self.stop.clone();
            let spinning = Arc::new(std::sync::Barrier::new(2));
            let started = spinning.clone();
            self.worker = Some(std::thread::spawn(move || {
                started.wait();
                while !stop.load(std::sync::atomic::Ordering::Acquire) {
                    health.not_ready("probe flapped");
                    health.ready();
                }
            }));
            spinning.wait();
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.stop();
            Ok(())
        })
    }
}

impl Drop for FlappingHealth {
    fn drop(&mut self) {
        self.stop();
    }
}

#[tokio::test]
async fn a_health_probe_racing_admission_activation_reports_an_error_instead_of_panicking() {
    for _ in 0..64 {
        let mut manager = PluginManager::new();
        manager.register(FlappingHealth::new()).unwrap();
        if manager.boot().await.is_err() {
            assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Failed);
            continue;
        }
        manager.shutdown().await.ok();
    }
}
