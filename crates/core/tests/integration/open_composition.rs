use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{
    HttpStage, LifecyclePhase, Plugin, PluginBuild, PluginDependencies, PluginFuture,
    PluginManager, PluginReady, PluginRegistry, PluginResult, PluginStart, PublicHttpGraphs,
    SealedHttpPipeline,
};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

struct Seed(u8);

struct Observed(u8);

struct StatePlugin;

impl Plugin for StatePlugin {
    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        let seed = context.require_state::<Seed>()?;
        context.provide(Observed(seed.0 + 1))?;
        Ok(())
    }
}

struct RoutePlugin;

impl Plugin for RoutePlugin {
    fn start<'a>(&'a mut self, context: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            context.http_transform(HttpStage::ApplicationHooks, |graphs| {
                graphs.map_main(|router| {
                    router.route("/plugin", get(|| async { StatusCode::NO_CONTENT }))
                })
            })
        })
    }
}

struct HostPlugin {
    pipeline: Arc<Mutex<Option<SealedHttpPipeline>>>,
}

impl Plugin for HostPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<RoutePlugin>();
    }

    fn ready<'a>(&'a mut self, context: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            *self.pipeline.lock().unwrap() = Some(context.seal_http_pipeline()?);
            Ok(())
        })
    }
}

#[tokio::test]
async fn direct_assembly_owns_state_plugins_http_and_shutdown() {
    let pipeline = Arc::new(Mutex::new(None));
    let mut registry = PluginRegistry::new();
    registry.try_register(StatePlugin).unwrap();
    let mut host_registry = PluginRegistry::new();
    host_registry.try_register(RoutePlugin).unwrap();
    host_registry
        .try_register(HostPlugin {
            pipeline: pipeline.clone(),
        })
        .unwrap();
    registry.extend(host_registry);

    let mut manager = PluginManager::new();
    let seed = manager.provide(Seed(41)).unwrap();
    manager.register_all(registry).unwrap();
    manager.boot().await.unwrap();

    assert_eq!(seed.0, 41);
    assert_eq!(manager.app_state().require::<Observed>().unwrap().0, 42);
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Ready);

    let sealed = pipeline.lock().unwrap().take().unwrap();
    let graphs = sealed.apply(PublicHttpGraphs::new(Router::new(), None));
    let (http, websocket) = graphs.into_parts();
    assert!(websocket.is_none());
    let response = http
        .oneshot(
            Request::get("/plugin")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(manager.app_state().get::<Seed>().is_none());
}
