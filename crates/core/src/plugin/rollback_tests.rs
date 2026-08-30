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
