//! `AppCtxDevice`、axum `DeviceInfo` / `ClientHints` 提取器与插件生命周期集成测试。

use axum::body::{to_bytes, Body};
use axum::http::{HeaderValue, Request};
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{
    AppState, LifecyclePhase, Plugin, PluginDeclaration, PluginResult, PluginRun, PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, AppErrCode, RequestContext, StatusCode};
use kxed_plugins::device::{AppCtxDevice, ClientHints, DeviceCapability, DeviceInfo, DevicePlugin};
use metrics_exporter_prometheus::PrometheusBuilder;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

async fn extract_device(info: DeviceInfo) -> String {
    format!(
        "{}/{:?}/{:?}/{:?}",
        info.device_type.as_str(),
        info.brand,
        info.browser_name,
        info.browser_version
    )
}

async fn via_ctx(ctx: AppCtx, hints: ClientHints) -> Result<String, AppErr> {
    let detector = ctx.device_detector()?;
    let info = detector.detect(
        "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36",
        &hints,
    );
    Ok(format!("{:?}/{:?}", info.brand, info.model))
}

fn routes() -> Router {
    Router::new()
        .route("/device", get(extract_device))
        .route("/ctx", get(via_ctx))
}

async fn call(
    state: &AppState,
    path: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, Option<String>, String) {
    let mut request = Request::get(path).body(Body::empty()).unwrap();
    for (name, value) in headers {
        request.headers_mut().insert(
            axum::http::HeaderName::try_from(*name).unwrap(),
            HeaderValue::from_str(value).unwrap(),
        );
    }
    request
        .extensions_mut()
        .insert(RequestContext::new("request", state.clone()));
    let response = routes().oneshot(request).await.unwrap();
    let status = response.status();
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(|code| code.as_str().to_owned());
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, code, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn http_extractor_and_app_ctx_detect_headers_and_hints() {
    let mut running = PluginHarness::new()
        .plugin(DevicePlugin::new())
        .boot()
        .await
        .unwrap();
    let state = running.app_state();

    let (status, code, body) = call(
        &state,
        "/device",
        &[
            (
                "user-agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/124.0.0.0 Safari/537.36",
            ),
            (
                "sec-ch-ua-full-version-list",
                "\"Google Chrome\";v=\"124.0.6367.207\"",
            ),
            ("sec-ch-ua-platform", "\"Windows\""),
            ("sec-ch-ua-platform-version", "\"15.0.0\""),
        ],
    )
    .await;
    assert_eq!((status, code), (StatusCode::OK, None));
    assert_eq!(
        body,
        "desktop/None/Some(\"Chrome\")/Some(\"124.0.6367.207\")"
    );

    let (status, _, body) = call(&state, "/ctx", &[("sec-ch-ua-model", "\"ALN-AL00\"")]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "Some(\"Huawei\")/Some(\"ALN-AL00\")");

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn extractor_without_registered_device_plugin_returns_state_not_registered() {
    let (status, code, _) = call(&AppState::default(), "/device", &[]).await;
    assert_eq!(
        (status, code),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("state_not_registered".to_owned())
        )
    );
}

struct DependentPlugin {
    rounds: Arc<Mutex<Vec<String>>>,
}

impl Plugin for DependentPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<DeviceCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let detector = ctx.require_state::<kxed_plugins::device::DeviceDetector>()?;
        let info =
            detector.detect_user_agent("Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X)");
        self.rounds
            .lock()
            .unwrap()
            .push(format!("start:{}", info.brand.unwrap_or_default()));
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        let detector = ctx.require_state::<kxed_plugins::device::DeviceDetector>()?;
        let info =
            detector.detect_user_agent("Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X)");
        self.rounds
            .lock()
            .unwrap()
            .push(format!("drain:{}", info.brand.unwrap_or_default()));
        Ok(())
    }
}

#[tokio::test]
async fn detector_stays_available_across_plugin_startup_and_drain() {
    let rounds = Arc::new(Mutex::new(Vec::new()));
    let mut running = PluginHarness::new()
        .plugin(DependentPlugin {
            rounds: rounds.clone(),
        })
        .plugin(DevicePlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(running.status::<DevicePlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*rounds.lock().unwrap(), vec!["start:Apple", "drain:Apple"]);
}

#[test]
fn prometheus_metrics_record_lookups_cache_hits_misses_and_reloads() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();

    metrics::with_local_recorder(&recorder, || {
        let detector = kxed_plugins::device::DeviceDetector::builtin();
        let ua = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1";
        let _ = detector.detect_user_agent(ua);
        let _ = detector.detect_user_agent(ua);
        let _ = detector.detect_user_agent("curl/8.7.1");
        let _ = detector.detect_user_agent("");
        let _ = detector.reload_from_json(br#"{"version":"bad"}"#);
        detector
            .reload_from_json(
                br#"{"version":"m1","apps":[{"regex":"MetricApp/","name":"MetricApp"}]}"#,
            )
            .unwrap();
    });

    let rendered = handle.render();
    assert!(
        rendered.contains("kxed_device_lookup_total{outcome=\"matched\"} 2"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_device_lookup_total{outcome=\"bot\"} 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_device_lookup_total{outcome=\"unknown\"} 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_device_cache_hit_total 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_device_cache_miss_total 3"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_device_rules_reload_total{outcome=\"invalid\"} 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_device_rules_reload_total{outcome=\"reloaded\"} 1"),
        "{rendered}"
    );
}
