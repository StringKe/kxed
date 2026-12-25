use super::*;
use crate::plugin::{LifecyclePhase, Plugin, PluginBuild, PluginHealth, PluginRun, PluginStop};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

mod reserved_path;
mod ws_route;

#[derive(Deserialize, Serialize)]
struct TestConfig {
    label: String,
    limit: usize,
}

impl ConfigSection for TestConfig {
    const NAMESPACE: &'static str = "test_plugin";

    fn defaults() -> Value {
        json!({"label": "default", "limit": 1})
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ObservedConfig {
    label: String,
    limit: usize,
    seed: u8,
}

struct HostSeed(u8);

struct ProbePlugin {
    events: Arc<Mutex<Vec<&'static str>>>,
    health: Arc<Mutex<Option<PluginHealth>>>,
}

impl Plugin for ProbePlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> crate::plugin::PluginResult {
        self.events.lock().unwrap().push("build");
        let config = ctx.config::<TestConfig>()?;
        let seed = ctx.require_state::<HostSeed>()?;
        ctx.provide(ObservedConfig {
            label: config.label.clone(),
            limit: config.limit,
            seed: seed.0,
        })?;
        Ok(())
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        self.events.lock().unwrap().push("start");
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        self.events.lock().unwrap().push("ready");
        *self.health.lock().unwrap() = Some(ctx.health());
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.events.lock().unwrap().push("shutdown");
        Ok(())
    }
}

#[tokio::test]
async fn harness_exposes_isolated_config_state_health_and_lifecycle() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let health = Arc::new(Mutex::new(None));
    let plugin = ProbePlugin {
        events: events.clone(),
        health: health.clone(),
    };
    let mut running = PluginHarness::new()
        .config(TestConfig {
            label: "configured".into(),
            limit: 8,
        })
        .config_override("test_plugin.limit", 13)
        .state(HostSeed(7))
        .plugin(plugin)
        .boot()
        .await
        .unwrap();

    assert_eq!(running.config_repository().unwrap().environment(), "test");
    assert_eq!(running.config::<TestConfig>().unwrap().limit, 13);
    assert_eq!(
        *running.require_state::<ObservedConfig>().unwrap(),
        ObservedConfig {
            label: "configured".into(),
            limit: 13,
            seed: 7,
        }
    );
    assert!(running.readiness().is_ready());
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);
    assert_eq!(running.statuses().len(), 1);
    assert!(running.status::<ProbePlugin>().unwrap().ready);

    let plugin_health = health.lock().unwrap().clone().unwrap();
    plugin_health.not_ready("dependency unavailable");
    assert!(!running.readiness().is_ready());
    assert_eq!(
        running
            .status::<ProbePlugin>()
            .unwrap()
            .transient_reason
            .as_deref(),
        Some("dependency unavailable")
    );
    plugin_health.ready();
    assert!(running.readiness().is_ready());

    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
    assert_eq!(running.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(running.state::<ObservedConfig>().is_none());
    assert_eq!(
        *events.lock().unwrap(),
        ["build", "start", "ready", "shutdown"]
    );
}

struct ServicePlugin(Arc<AtomicBool>);

struct ServiceDrop(Arc<AtomicBool>);

impl Drop for ServiceDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Plugin for ServicePlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let dropped = ServiceDrop(self.0.clone());
        let stop = ctx.stop_token();
        ctx.spawn("test-service", async move {
            let _dropped = dropped;
            stop.cancelled().await;
            Ok(())
        })
    }
}

#[tokio::test]
async fn shutdown_waits_for_managed_service_exit() {
    let stopped = Arc::new(AtomicBool::new(false));
    let mut running = PluginHarness::new()
        .plugin(ServicePlugin(stopped.clone()))
        .boot()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
    assert!(stopped.load(Ordering::Acquire));
}

#[tokio::test]
async fn dropping_a_running_harness_fails_fast() {
    let running = PluginHarness::new().boot().await.unwrap();
    let panic = catch_unwind(AssertUnwindSafe(|| drop(running))).unwrap_err();
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str));
    assert_eq!(
        message,
        Some("RunningPluginHarness must be shut down explicitly")
    );
}

#[tokio::test]
async fn malformed_programmatic_override_is_reported_at_boot() {
    let error = PluginHarness::new()
        .config_override("", true)
        .boot()
        .await
        .err()
        .expect("an invalid config path must fail");
    assert!(matches!(error, PluginHarnessError::Config(_)));
}

struct HttpHookPlugin;

impl Plugin for HttpHookPlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> crate::plugin::PluginResult {
        ctx.provide(29_u64)?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(crate::plugin::HttpStage::ApplicationHooks, |graphs| {
            graphs.layer_all(crate::http::middleware::from_fn(
                |request: crate::http::extract::Request, next: crate::http::middleware::Next| async move {
                    let mut response = next.run(request).await;
                    response.headers_mut().insert(
                        "x-plugin-hook",
                        crate::http::HeaderValue::from_static("active"),
                    );
                    response
                },
            ))
        })
    }
}

async fn harness_context(context: crate::RequestContext) -> String {
    format!(
        "{}:{}",
        context.request_id(),
        context.state::<u64>().map_or(0, |value| *value)
    )
}

#[tokio::test]
async fn http_harness_applies_plugin_hooks_and_shared_request_context() {
    use crate::http::Router;
    use crate::http::body::Body;
    use crate::http::router::get;

    let routes = || Router::new().route("/", get(harness_context));
    let mut running = PluginHarness::new()
        .plugin(HttpHookPlugin)
        .boot_http(routes(), Some(routes()))
        .await
        .unwrap();

    for router in [running.http().unwrap(), running.websocket().unwrap()] {
        let response = router
            .call_oneshot(crate::http::Request::new(Body::empty()))
            .await;
        assert_eq!(response.headers()["x-plugin-hook"], "active");
        let body = crate::http::body::to_bytes(response.into_body(), 1_024)
            .await
            .unwrap();
        let body = std::str::from_utf8(&body).unwrap();
        assert!(body.starts_with("plugin-harness-"), "{body}");
        assert!(body.ends_with(":29"), "{body}");
    }

    running.shutdown().await.unwrap();
    assert!(running.http().is_none());
    assert!(running.websocket().is_none());
}

struct PresealedPipeline(Arc<AtomicBool>);

impl Plugin for PresealedPipeline {
    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let _pipeline = ctx.seal_http_pipeline()?;
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.0.store(true, Ordering::Release);
        Ok(())
    }
}

#[tokio::test]
async fn http_harness_cleans_up_when_a_plugin_preseals_the_pipeline() {
    let stopped = Arc::new(AtomicBool::new(false));
    let error = PluginHarness::new()
        .plugin(PresealedPipeline(stopped.clone()))
        .boot_http(crate::http::Router::new(), None)
        .await
        .err()
        .expect("a presealed pipeline must fail HTTP harness assembly");
    assert!(matches!(
        error,
        PluginHarnessError::Plugin(crate::plugin::PluginError::HttpPipelineAlreadySealed)
    ));
    assert!(stopped.load(Ordering::Acquire));
}

struct ObservedTopology(ProcessTopology);

struct TopologyProbe;

impl Plugin for TopologyProbe {
    fn build(&mut self, ctx: &mut PluginBuild) -> crate::plugin::PluginResult {
        let topology = ctx.require_state::<ProcessTopology>()?;
        ctx.provide(ObservedTopology(topology.as_ref().clone()))?;
        Ok(())
    }
}

#[tokio::test]
async fn harness_injects_the_process_topology_a_plugin_needs_to_diagnose_n_greater_than_one() {
    let mut single = PluginHarness::new()
        .plugin(TopologyProbe)
        .boot()
        .await
        .unwrap();
    assert!(
        !single
            .require_state::<ObservedTopology>()
            .unwrap()
            .0
            .is_clustered()
    );
    single.shutdown().await.unwrap();

    let mut clustered = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(TopologyProbe)
        .boot()
        .await
        .unwrap();
    assert!(
        clustered
            .require_state::<ObservedTopology>()
            .unwrap()
            .0
            .is_clustered()
    );
    clustered.shutdown().await.unwrap();
}

#[tokio::test]
async fn harness_bundle_expands_top_level_plugins_for_tests() {
    struct HarnessSampleBundle;

    impl crate::plugin::PluginBundle for HarnessSampleBundle {
        fn register(self, registry: &mut crate::plugin::PluginRegistry) -> PluginResult {
            registry.try_register(HttpHookPlugin)?;
            Ok(())
        }
    }

    let mut running = PluginHarness::new()
        .bundle(HarnessSampleBundle)
        .boot()
        .await
        .unwrap();
    assert_eq!(*running.require_state::<u64>().unwrap(), 29);
    running.shutdown().await.unwrap();
}
