use super::*;
use crate::plugin::{Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun};
use axum::Router;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

type Log = Arc<Mutex<Vec<&'static str>>>;

fn record_layer(
    graphs: PublicHttpGraphs,
    incoming: &'static str,
    outgoing: &'static str,
    log: Log,
) -> PublicHttpGraphs {
    graphs.layer_all(axum::middleware::from_fn(
        move |request: Request, next: Next| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push(incoming);
                let response: Response = next.run(request).await;
                log.lock().unwrap().push(outgoing);
                response
            }
        },
    ))
}

struct StagePlugin<const N: u8> {
    stage: HttpStage,
    incoming: &'static str,
    outgoing: &'static str,
    log: Log,
}

impl<const N: u8> Plugin for StagePlugin<N> {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        if N == 3 {
            dependencies.require::<StagePlugin<2>>();
        }
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let incoming = self.incoming;
        let outgoing = self.outgoing;
        let log = self.log.clone();
        ctx.http_transform(self.stage, move |graphs| {
            record_layer(graphs, incoming, outgoing, log)
        })
    }
}

struct SealPlugin {
    pipeline: Arc<Mutex<Option<SealedHttpPipeline>>>,
    rejected_after_seal: Arc<Mutex<bool>>,
}

impl Plugin for SealPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<StagePlugin<0>>();
        dependencies.require::<StagePlugin<1>>();
        dependencies.require::<StagePlugin<2>>();
        dependencies.require::<StagePlugin<3>>();
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let pipeline = ctx.seal_http_pipeline()?;
        let rejected = ctx
            .http_transform(HttpStage::ApplicationHooks, |graphs| graphs)
            .is_err();
        *self.rejected_after_seal.lock().unwrap() = rejected;
        *self.pipeline.lock().unwrap() = Some(pipeline);
        Ok(())
    }
}

fn stage<const N: u8>(
    stage: HttpStage,
    incoming: &'static str,
    outgoing: &'static str,
    log: &Log,
) -> StagePlugin<N> {
    StagePlugin {
        stage,
        incoming,
        outgoing,
        log: log.clone(),
    }
}

#[tokio::test]
async fn stage_and_plugin_graph_order_compile_into_one_router_graph() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let pipeline = Arc::new(Mutex::new(None));
    let rejected = Arc::new(Mutex::new(false));
    let mut manager = PluginManager::new();
    manager
        .register(SealPlugin {
            pipeline: pipeline.clone(),
            rejected_after_seal: rejected.clone(),
        })
        .unwrap();
    manager
        .register(stage::<3>(
            HttpStage::ApplicationHooks,
            "b.in",
            "b.out",
            &log,
        ))
        .unwrap();
    manager
        .register(stage::<1>(
            HttpStage::Authentication,
            "auth.in",
            "auth.out",
            &log,
        ))
        .unwrap();
    manager
        .register(stage::<2>(
            HttpStage::ApplicationHooks,
            "a.in",
            "a.out",
            &log,
        ))
        .unwrap();
    manager
        .register(stage::<0>(
            HttpStage::Security,
            "security.in",
            "security.out",
            &log,
        ))
        .unwrap();
    manager.boot().await.unwrap();

    let handler_log = log.clone();
    let router = Router::new().route(
        "/",
        get(move || {
            let log = handler_log.clone();
            async move {
                log.lock().unwrap().push("handler");
                "ok"
            }
        }),
    );
    let pipeline = pipeline.lock().unwrap().take().unwrap();
    let (router, websocket) = pipeline
        .apply(PublicHttpGraphs::new(router, None))
        .into_parts();
    assert!(websocket.is_none());
    let response = router
        .oneshot(
            Request::builder()
                .uri("/")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    assert_eq!(
        *log.lock().unwrap(),
        [
            "security.in",
            "auth.in",
            "a.in",
            "b.in",
            "handler",
            "b.out",
            "a.out",
            "auth.out",
            "security.out",
        ]
    );
    assert!(*rejected.lock().unwrap());
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn duplicate_singleton_stage_fails_during_start() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager
        .register(stage::<0>(HttpStage::Security, "one.in", "one.out", &log))
        .unwrap();
    manager
        .register(stage::<4>(HttpStage::Security, "two.in", "two.out", &log))
        .unwrap();
    let error = manager.boot().await.unwrap_err().to_string();
    assert!(error.contains("HTTP stage Security"), "{error}");
}

struct RoutesPlugin;

impl Plugin for RoutesPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<StagePlugin<5>>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            graphs.merge_main(Router::new().route("/extra", get(|| async { "extra" })))
        })
    }
}

struct Sealer(Arc<Mutex<Option<SealedHttpPipeline>>>);

impl Plugin for Sealer {
    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
    }
}

async fn hooks_seen_by_dependent_route(routes_registered_first: bool) -> Vec<&'static str> {
    let log = Arc::new(Mutex::new(Vec::new()));
    let sealed = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.register(Sealer(sealed.clone())).unwrap();
    let hooks = stage::<5>(HttpStage::ApplicationHooks, "hook.in", "hook.out", &log);
    if routes_registered_first {
        manager.register(RoutesPlugin).unwrap();
        manager.register(hooks).unwrap();
    } else {
        manager.register(hooks).unwrap();
        manager.register(RoutesPlugin).unwrap();
    }
    manager.boot().await.unwrap();
    let pipeline = sealed.lock().unwrap().take().unwrap();
    let (router, _) = pipeline
        .apply(PublicHttpGraphs::new(Router::new(), None))
        .into_parts();
    let request = Request::builder()
        .uri("/extra")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    manager.shutdown().await.unwrap();
    let seen = log.lock().unwrap().clone();
    seen
}

#[tokio::test]
async fn a_required_hook_layer_wraps_routes_merged_by_its_dependent_in_any_registration_order() {
    for routes_registered_first in [true, false] {
        assert_eq!(
            hooks_seen_by_dependent_route(routes_registered_first).await,
            ["hook.in", "hook.out"],
            "routes_registered_first={routes_registered_first}"
        );
    }
}

struct RetainContext(Arc<Mutex<Option<PluginRun>>>);

impl Plugin for RetainContext {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx);
        Ok(())
    }
}

#[tokio::test]
async fn registration_requires_an_active_lifecycle_context() {
    let retained = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.register(RetainContext(retained.clone())).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let context = retained.lock().unwrap().take().unwrap();
    let error = context
        .http_transform(HttpStage::ApplicationHooks, |graphs| graphs)
        .unwrap_err();
    assert!(matches!(
        error,
        crate::plugin::PluginError::InactiveContext { .. }
    ));
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn request_scope_stage_allows_multiple_plugins_between_security_and_session() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let sealed = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.register(Sealer(sealed.clone())).unwrap();
    manager
        .register(stage::<0>(HttpStage::Security, "sec.in", "sec.out", &log))
        .unwrap();
    manager
        .register(stage::<1>(
            HttpStage::RequestScope,
            "scope1.in",
            "scope1.out",
            &log,
        ))
        .unwrap();
    manager
        .register(stage::<2>(
            HttpStage::RequestScope,
            "scope2.in",
            "scope2.out",
            &log,
        ))
        .unwrap();
    manager
        .register(stage::<3>(HttpStage::Session, "sess.in", "sess.out", &log))
        .unwrap();
    manager
        .register(stage::<4>(
            HttpStage::Authentication,
            "auth.in",
            "auth.out",
            &log,
        ))
        .unwrap();
    manager.boot().await.unwrap();

    let pipeline = sealed.lock().unwrap().take().unwrap();
    let (router, _) = pipeline
        .apply(PublicHttpGraphs::new(
            Router::new().route("/", get(|| async { "ok" })),
            None,
        ))
        .into_parts();
    let response = router
        .oneshot(
            Request::builder()
                .uri("/")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    assert_eq!(
        *log.lock().unwrap(),
        [
            "sec.in",
            "scope1.in",
            "scope2.in",
            "sess.in",
            "auth.in",
            "auth.out",
            "sess.out",
            "scope2.out",
            "scope1.out",
            "sec.out",
        ]
    );
    manager.shutdown().await.unwrap();
}

struct HostOuterSecurityPlugin(Arc<Mutex<Vec<&'static str>>>);

impl Plugin for HostOuterSecurityPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let log = self.0.clone();
        ctx.http_host_outer_security(move |graphs| {
            graphs.layer_all(axum::middleware::from_fn(
                move |request: Request, next: Next| {
                    let log = log.clone();
                    async move {
                        log.lock().unwrap().push("host.in");
                        let response = next.run(request).await;
                        log.lock().unwrap().push("host.out");
                        response
                    }
                },
            ))
        })
    }
}

#[tokio::test]
async fn host_outer_security_coexists_with_plugin_security_inside_error_pages() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let sealed = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.register(Sealer(sealed.clone())).unwrap();
    manager
        .register(stage::<0>(HttpStage::ErrorPages, "err.in", "err.out", &log))
        .unwrap();
    manager
        .register(HostOuterSecurityPlugin(log.clone()))
        .unwrap();
    manager
        .register(stage::<1>(HttpStage::Security, "sec.in", "sec.out", &log))
        .unwrap();
    manager.boot().await.unwrap();

    let pipeline = sealed.lock().unwrap().take().unwrap();
    let (router, _) = pipeline
        .apply(PublicHttpGraphs::new(
            Router::new().route("/", get(|| async { "ok" })),
            None,
        ))
        .into_parts();
    let response = router
        .oneshot(
            Request::builder()
                .uri("/")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    assert_eq!(
        *log.lock().unwrap(),
        [
            "err.in", "host.in", "sec.in", "sec.out", "host.out", "err.out"
        ]
    );
    manager.shutdown().await.unwrap();
}
