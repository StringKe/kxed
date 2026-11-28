use crate::security::SecurityPlugin;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun, PublicHttpGraphs,
    SealedHttpPipeline,
};
use kxed_core::{ConfigLoader, ConfigRepository, ProcessTopology};
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

type PipelineSlot = Arc<Mutex<Option<SealedHttpPipeline>>>;

struct SealPipeline(PipelineSlot);

impl Plugin for SealPipeline {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<SecurityPlugin>();
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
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
    secured_with(SecurityPlugin::new(), repository, http, websocket).await
}

pub(crate) async fn secured_with(
    plugin: SecurityPlugin,
    repository: ConfigRepository,
    http: Router,
    websocket: Option<Router>,
) -> TestApp {
    let pipeline = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.register(SealPipeline(pipeline.clone())).unwrap();
    manager.register(plugin).unwrap();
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

/// kxed host 给每个连接注入 `ConnectInfo`；oneshot 请求要手工补上才能按对端分 key。
pub(crate) fn from_peer(mut request: Request<Body>, ip: impl Into<IpAddr>) -> Request<Body> {
    let peer = SocketAddr::from((ip, 40_000));
    request.extensions_mut().insert(ConnectInfo(peer));
    request
}

pub(crate) async fn body_text(body: Body) -> String {
    let bytes = body.collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}
