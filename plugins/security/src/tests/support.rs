use crate::SecurityPlugin;
use axum::body::Body;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::plugin::{
    Plugin, PluginDependencies, PluginFuture, PluginManager, PluginReady, PublicHttpGraphs,
    SealedHttpPipeline,
};
use kxed_core::{ConfigLoader, ConfigRepository};
use serde_json::Value;
use std::sync::{Arc, Mutex};

type PipelineSlot = Arc<Mutex<Option<SealedHttpPipeline>>>;

struct SealPipeline(PipelineSlot);

impl Plugin for SealPipeline {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<SecurityPlugin>();
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
            Ok(())
        })
    }
}

pub(crate) struct TestApp {
    pub(crate) manager: PluginManager,
    pub(crate) http: Router,
    pub(crate) websocket: Option<Router>,
}

pub(crate) fn repository(overrides: &[(&str, Value)]) -> ConfigRepository {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader.load().unwrap()
}

pub(crate) async fn secured(
    repository: ConfigRepository,
    http: Router,
    websocket: Option<Router>,
) -> TestApp {
    let pipeline = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SealPipeline(pipeline.clone())).unwrap();
    manager.register(SecurityPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let sealed = pipeline.lock().unwrap().take().unwrap();
    let (http, websocket) = sealed
        .apply(PublicHttpGraphs::new(http, websocket))
        .into_parts();
    TestApp {
        manager,
        http,
        websocket,
    }
}

pub(crate) async fn body_text(body: Body) -> String {
    let bytes = body.collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}
