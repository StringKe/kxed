use super::PluginHarness;
use crate::plugin::{
    Plugin, PluginBuild, PluginFuture, PluginReady, PluginResult, PluginShutdown, PluginStart,
};
use crate::WsRoutes;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct WsRoutePlugin;

impl Plugin for WsRoutePlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.require_state::<WsRoutes>()?
            .ws("/_probe", |_socket| async { Ok(()) })?;
        Ok(())
    }
}

#[tokio::test]
async fn harness_boots_a_plugin_that_registers_websocket_routes() {
    let mut running = PluginHarness::new()
        .plugin(WsRoutePlugin)
        .boot()
        .await
        .unwrap();

    assert_eq!(running.ws_route_paths(), vec!["/_probe"]);
    assert!(running.ws_routes()[0].get.is_none());

    let registry = running.require_state::<WsRoutes>().unwrap();
    assert!(registry.ws("/_late", |_socket| async { Ok(()) }).is_err());

    running.shutdown().await.unwrap();
}

struct StartRoute;

impl Plugin for StartRoute {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.require_state::<WsRoutes>()?
                .ws("/_start", |_socket| async { Ok(()) })
        })
    }
}

#[tokio::test]
async fn harness_accepts_websocket_routes_registered_in_start() {
    let mut running = PluginHarness::new()
        .plugin(StartRoute)
        .boot()
        .await
        .unwrap();
    assert_eq!(running.ws_route_paths(), vec!["/_start"]);
    running.shutdown().await.unwrap();
}

struct ReadyRoute;

impl Plugin for ReadyRoute {
    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.require_state::<WsRoutes>()?
                .ws("/_ready", |_socket| async { Ok(()) })
        })
    }
}

#[tokio::test]
async fn harness_rejects_websocket_routes_registered_in_ready() {
    let error = PluginHarness::new()
        .plugin(ReadyRoute)
        .boot()
        .await
        .err()
        .expect("ready registration must fail boot")
        .to_string();
    assert!(error.contains("already sealed"), "{error}");
}

struct EarlySeal(Arc<AtomicBool>);

impl Plugin for EarlySeal {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move { ctx.require_state::<WsRoutes>()?.seal().map(|_| ()) })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        })
    }
}

#[tokio::test]
async fn harness_shuts_down_plugins_when_websocket_route_seal_fails() {
    let shut_down = Arc::new(AtomicBool::new(false));
    let error = PluginHarness::new()
        .plugin(EarlySeal(shut_down.clone()))
        .boot()
        .await
        .err()
        .expect("a second seal must fail boot")
        .to_string();
    assert!(error.contains("already sealed"), "{error}");
    assert!(shut_down.load(Ordering::SeqCst));
}
