use futures_util::FutureExt;
use kxed_core::plugin::{
    Plugin, PluginFuture, PluginManager, PluginReady, PluginShutdown, PluginStart,
};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct Observed {
    service_released: AtomicBool,
    shutdown_after_service: AtomicBool,
}

struct Resource;
struct ServiceResource(Arc<Observed>);

impl Drop for ServiceResource {
    fn drop(&mut self) {
        self.0.service_released.store(true, Ordering::Release);
    }
}

struct Owner {
    observed: Arc<Observed>,
    fail_ready: bool,
}

impl Plugin for Owner {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(Resource)?;
            let resource = ServiceResource(self.observed.clone());
            let stop = ctx.stop_token();
            ctx.spawn("owned-resource", async move {
                let _resource = resource;
                stop.cancelled().await;
                Ok(())
            })
        })
    }

    fn ready<'a>(&'a mut self, _: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            if self.fail_ready {
                Err("injected readiness failure".into())
            } else {
                Ok(())
            }
        })
    }

    fn shutdown<'a>(&'a mut self, _: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.observed.shutdown_after_service.store(
                self.observed.service_released.load(Ordering::Acquire),
                Ordering::Release,
            );
            Ok(())
        })
    }
}

fn manager(observed: &Arc<Observed>, fail_ready: bool) -> PluginManager {
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::MAX);
    manager
        .register(Owner {
            observed: observed.clone(),
            fail_ready,
        })
        .unwrap();
    manager
}

#[tokio::test]
async fn a_large_shutdown_window_does_not_skip_owned_resource_cleanup() {
    let observed = Arc::new(Observed::default());
    let mut manager = manager(&observed, false);
    manager.boot().await.unwrap();
    let result = AssertUnwindSafe(manager.shutdown()).catch_unwind().await;
    let released = observed.shutdown_after_service.load(Ordering::Acquire);
    let state_cleared = manager.app_state().require::<Resource>().is_err();
    if result.is_err() {
        manager.set_shutdown_timeout(Duration::from_secs(1));
        manager.shutdown().await.unwrap();
    }
    assert!(
        matches!(result, Ok(Ok(()))),
        "shutdown failed before cleanup; resource_released={released}, state_cleared={state_cleared}"
    );
    assert!(released && state_cleared);
}

#[tokio::test]
async fn a_large_rollback_window_preserves_the_startup_error_and_releases_resources() {
    let observed = Arc::new(Observed::default());
    let mut manager = manager(&observed, true);
    let result = AssertUnwindSafe(manager.boot()).catch_unwind().await;
    let released = observed.shutdown_after_service.load(Ordering::Acquire);
    let state_cleared = manager.app_state().require::<Resource>().is_err();
    if result.is_err() {
        manager.set_shutdown_timeout(Duration::from_secs(1));
        manager.shutdown().await.unwrap();
    }
    let Ok(Err(error)) = result else {
        panic!("rollback did not return its startup error; resource_released={released}, state_cleared={state_cleared}");
    };
    assert!(error.to_string().contains("injected readiness failure"));
    assert!(released && state_cleared);
}
