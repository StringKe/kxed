use super::*;
use crate::web_ssr::WebSsrPlugin;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use kxed_core::ConfigLoader;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_runtime::procedure::ProcedurePlugin;

#[test]
fn check_type_config_validates_mount_origin_csp_and_dir() {
    let dir = make_ssr_dir(
        r#"export async function render() { return { status: 200, html: '<p>ok</p>' }; }"#,
    );

    // 缺失 dir 被 check_type_config 拒绝。
    let missing_dir = ConfigLoader::testing().load().unwrap();
    let err = WebSsrPlugin::check_type_config(&ProcessLocalProbe::new(missing_dir, Vec::new()))
        .expect_err("missing dir");
    assert!(err.is_configuration(), "{err}");

    // 不存在的目录被拒绝。
    let absent_dir = ConfigLoader::testing()
        .with_override(
            "web_ssr.dir",
            dir.path().join("absent").display().to_string(),
        )
        .unwrap()
        .load()
        .unwrap();
    assert!(
        WebSsrPlugin::check_type_config(&ProcessLocalProbe::new(absent_dir, Vec::new())).is_err()
    );

    // 非法 mount_path 被拒绝。
    let bad_mount = ConfigLoader::testing()
        .with_override("web_ssr.dir", dir.path().display().to_string())
        .unwrap()
        .with_override("web_ssr.mount_path", "no-leading-slash")
        .unwrap()
        .load()
        .unwrap();
    assert!(
        WebSsrPlugin::check_type_config(&ProcessLocalProbe::new(bad_mount, Vec::new())).is_err()
    );

    // 非法 origin 与 csp_policy 被拒绝。
    let bad_origin = ConfigLoader::testing()
        .with_override("web_ssr.dir", dir.path().display().to_string())
        .unwrap()
        .with_override("web_ssr.origin", "https://app.test/with-path")
        .unwrap()
        .load()
        .unwrap();
    assert!(
        WebSsrPlugin::check_type_config(&ProcessLocalProbe::new(bad_origin, Vec::new())).is_err()
    );

    let bad_csp = ConfigLoader::testing()
        .with_override("web_ssr.dir", dir.path().display().to_string())
        .unwrap()
        .with_override("web_ssr.csp_policy", "default-src 'self'\r\nX-Evil: 1")
        .unwrap()
        .load()
        .unwrap();
    assert!(WebSsrPlugin::check_type_config(&ProcessLocalProbe::new(bad_csp, Vec::new())).is_err());

    // 完整合法配置通过。
    let ok = ConfigLoader::testing()
        .with_override("web_ssr.dir", dir.path().display().to_string())
        .unwrap()
        .with_override("web_ssr.mount_path", "/app")
        .unwrap()
        .with_override("web_ssr.origin", "https://app.test")
        .unwrap()
        .with_override("web_ssr.csp_policy", "default-src 'self' 'nonce-{nonce}'")
        .unwrap()
        .load()
        .unwrap();
    WebSsrPlugin::check_type_config(&ProcessLocalProbe::new(ok, Vec::new()))
        .expect("valid web_ssr config passes check_type_config");
}

#[tokio::test]
async fn ready_refreshes_api_version_from_late_rpc_state() {
    let ssr_js = r#"
        export async function render(req) {
            return { status: 200, html: '<p>v=' + req.context.apiVersion + '</p>' };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);
    // 先注册 WebSsrPlugin 再注册 ProcedurePlugin，确保 WebSsrPlugin::start 早于 ProcedurePlugin::start，验证 ready() 刷新。
    let mut running = PluginHarness::new()
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.test"),
        )
        .plugin(ProcedurePlugin::new().with_api_version(3))
        .boot_http(Router::new(), None)
        .await
        .expect("boot");
    let router = running.http().unwrap();
    let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let html = read_body_string(resp).await;
    assert!(html.contains("<p>v=3</p>"), "{html}");
    running.shutdown().await.unwrap();
}

#[cfg(feature = "auth")]
#[tokio::test]
async fn web_ssr_registers_anonymous_paths_without_punching_through_api() {
    use crate::auth::AuthPlugin;
    use axum::routing::get;

    let ssr_js = r#"export async function render() { return { status: 200, html: '<p>hi</p>' }; }"#;
    let dir = make_ssr_dir(ssr_js);
    let api = Router::new().route("/api/private", get(|| async { "secret" }));

    let mut running = PluginHarness::new()
        .config_override("auth.default_policy", "required")
        .plugin(AuthPlugin::new())
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.test"),
        )
        .boot_http(api, None)
        .await
        .expect("boot");
    let router = running.http().unwrap();

    // 首页与静态资产匿名放行。
    let root = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(root.status(), StatusCode::OK);
    let asset = get_response(
        &router,
        Request::get("/assets/app-1a2b3c4d.js")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(asset.status(), StatusCode::OK);

    // 同进程受保护 API 依然返回 401。
    let secret = get_response(
        &router,
        Request::get("/api/private").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(secret.status(), StatusCode::UNAUTHORIZED);
    running.shutdown().await.unwrap();

    // 关闭 public 后，首页也受 AuthLayer 保护。
    let mut private_ssr = PluginHarness::new()
        .config_override("auth.default_policy", "required")
        .plugin(AuthPlugin::new())
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.test")
                .with_public(false),
        )
        .boot_http(Router::new(), None)
        .await
        .expect("boot private ssr");
    let root_priv = get_response(
        &private_ssr.http().unwrap(),
        Request::get("/").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(root_priv.status(), StatusCode::UNAUTHORIZED);
    private_ssr.shutdown().await.unwrap();
}

#[cfg(all(feature = "settings", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn web_ssr_reads_feature_flags_dynamically_after_startup() {
    use crate::seaorm::{MigrationLock, SeaOrmPlugin};
    use crate::settings::{FeatureRollout, Features, SettingsPlugin};

    let ssr_js = r#"
        export async function render(req) {
            return { status: 200, html: '<p>beta=' + String(req.context.flags.beta_ui) + '</p>' };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("web_ssr_test")))
        .plugin(SettingsPlugin::new().with_feature("beta_ui", FeatureRollout::none()))
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.test"),
        )
        .boot_http(Router::new(), None)
        .await
        .expect("boot with settings");
    let router = running.http().unwrap();
    let before = read_body_string(
        get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await,
    )
    .await;
    assert!(before.contains("<p>beta=false</p>"), "{before}");

    // 运行时打开特性开关后，下一次 SSR 渲染立即读到 true。
    let features = running.require_state::<Features>().unwrap();
    features.enable("beta_ui", None).await.unwrap();
    let after = read_body_string(
        get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await,
    )
    .await;
    assert!(after.contains("<p>beta=true</p>"), "{after}");
    running.shutdown().await.unwrap();
}
