use crate::openapi::OpenApiPlugin;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use kxed_core::ConfigLoader;
use kxed_core::plugin::{Plugin, PluginResult, PluginRun};
use kxed_core::testing::PluginHarness;
use kxed_runtime::procedure::RpcEndpoint;
use serde_json::Value;
use tower::ServiceExt as _;

async fn fetch(router: &axum::Router, path: &str) -> (StatusCode, String) {
    let response = router
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// 模拟晚于 `OpenApiPlugin` 启动才注入 `RpcEndpoint` 的插件（复现 `DefaultAssembly` 强排 `ProcedurePlugin` 在后的真实场景）。
struct LateRpcProvider;

impl Plugin for LateRpcProvider {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.provide(RpcEndpoint { api_version: 2 })?;
        Ok(())
    }
}

#[tokio::test]
async fn openapi_reads_late_rpc_endpoint_during_ready() {
    let mut running = PluginHarness::new()
        .plugin(OpenApiPlugin::new())
        .plugin(LateRpcProvider)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot");
    let http = running.http().unwrap();
    let (status, body) = fetch(&http, "/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    let doc: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(doc["openapi"], "3.1.0");
    assert!(running.state::<RpcEndpoint>().is_some());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn asyncapi_path_can_be_customized_or_disabled() {
    // 1. 通过配置关闭 asyncapi_path（空字符串）。
    let repo = ConfigLoader::testing()
        .with_override("openapi.asyncapi_path", "")
        .unwrap()
        .load()
        .unwrap();
    let routes = OpenApiPlugin::new().routes(&repo).unwrap();
    assert_eq!(
        routes.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
        vec!["/openapi.json"]
    );

    let mut disabled = PluginHarness::new()
        .config_override("openapi.asyncapi_path", "")
        .plugin(OpenApiPlugin::new())
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let http = disabled.http().unwrap();
    assert_eq!(fetch(&http, "/openapi.json").await.0, StatusCode::OK);
    assert_eq!(
        fetch(&http, "/asyncapi.json").await.0,
        StatusCode::NOT_FOUND
    );
    disabled.shutdown().await.unwrap();

    // 2. 通过 builder 关闭或自定义路径。
    let mut custom = PluginHarness::new()
        .plugin(OpenApiPlugin::new().with_asyncapi_path("/spec/asyncapi.json"))
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let http = custom.http().unwrap();
    assert_eq!(
        fetch(&http, "/asyncapi.json").await.0,
        StatusCode::NOT_FOUND
    );
    let (status, body) = fetch(&http, "/spec/asyncapi.json").await;
    assert_eq!(status, StatusCode::OK);
    let spec: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(spec["asyncapi"], "3.0.0");
    custom.shutdown().await.unwrap();

    let mut turned_off = PluginHarness::new()
        .plugin(OpenApiPlugin::new().without_asyncapi())
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let http = turned_off.http().unwrap();
    assert_eq!(
        fetch(&http, "/asyncapi.json").await.0,
        StatusCode::NOT_FOUND
    );
    turned_off.shutdown().await.unwrap();
}

#[cfg(feature = "auth")]
#[tokio::test]
async fn openapi_anonymous_paths_registration_is_explicit_and_controlled() {
    use crate::auth::AuthPlugin;

    // 默认 public = false：在 auth.default_policy = required 下受保护返回 401。
    let mut private_app = PluginHarness::new()
        .config_override("auth.default_policy", "required")
        .config_override("openapi.docs_path", "/docs")
        .plugin(AuthPlugin::new())
        .plugin(OpenApiPlugin::new())
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let http = private_app.http().unwrap();
    assert_eq!(
        fetch(&http, "/openapi.json").await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        fetch(&http, "/asyncapi.json").await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(fetch(&http, "/docs").await.0, StatusCode::UNAUTHORIZED);
    private_app.shutdown().await.unwrap();

    // 显式开启 public = true：GET 文档、AsyncAPI 与参考页静态脚本匿名放行。
    let mut public_app = PluginHarness::new()
        .config_override("auth.default_policy", "required")
        .config_override("openapi.docs_path", "/docs")
        .plugin(AuthPlugin::new())
        .plugin(OpenApiPlugin::new().with_public(true))
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let http = public_app.http().unwrap();
    assert_eq!(fetch(&http, "/openapi.json").await.0, StatusCode::OK);
    assert_eq!(fetch(&http, "/asyncapi.json").await.0, StatusCode::OK);
    assert_eq!(fetch(&http, "/docs").await.0, StatusCode::OK);
    assert_eq!(fetch(&http, "/docs/init.js").await.0, StatusCode::OK);
    assert_eq!(fetch(&http, "/docs/scalar.js").await.0, StatusCode::OK);
    public_app.shutdown().await.unwrap();
}
