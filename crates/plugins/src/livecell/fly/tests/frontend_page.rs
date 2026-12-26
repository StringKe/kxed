//! `Panel::frontend_page` 的 HTTP 合同：页面走 Fly 外壳与登录跳转，`{page}/__frontend/` 下的静态产物、上下文与 Procedure 调用桥按同一份准入裁决，调用桥要求会话 CSRF。

use super::frontend_shell::{Board, LockedBoard};
use super::seaorm::{PASSWORD, TOTP_KEY, database, plugin};
use crate::livecell::LivecellPlugin;
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::{HeaderMap, Request, StatusCode, header};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::fly::{
    FrontendAssets, FrontendCsp, FrontendCtx, FrontendPage, Panel, PanelTheme, ResourceError,
};
use kxed_livecell::sdui::{PageLanguage, Viewer};
use kxed_runtime::procedure::query;
use serde_json::{Value, json};

pub(super) const INDEX: &[u8] = b"<!doctype html><script src=\"app.js\"></script>";
const APP: &[u8] = b"console.log('editor')";

#[query(name = "lc.fly.frontend_whoami")]
async fn frontend_whoami(ctx: &AppCtx) -> Result<Value, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(json!({"subject": identity.subject(), "tenant": identity.tenant()}))
}

struct Editor;

impl FrontendPage for Editor {
    fn route() -> &'static str {
        "editor/{record}"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "Editor".to_string()
    }

    fn is_in_navigation() -> bool {
        false
    }

    fn assets(&self) -> FrontendAssets {
        FrontendAssets::embedded([("index.html", INDEX), ("app.js", APP)])
    }

    async fn context(&self, request: FrontendCtx<'_>) -> Result<Value, ResourceError> {
        Ok(json!({"record": request.params.get("record")}))
    }

    fn csp(&self) -> FrontendCsp {
        FrontendCsp::new().frame_src(["'self'", "https://preview.example.com"])
    }
}

struct Locked;

impl FrontendPage for Locked {
    fn route() -> &'static str {
        "locked"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "Locked".to_string()
    }

    async fn allows(&self, _: &Viewer) -> Result<bool, ResourceError> {
        Ok(false)
    }

    fn assets(&self) -> FrontendAssets {
        FrontendAssets::embedded([("index.html", INDEX)])
    }
}

pub(super) struct Reply {
    pub(super) status: StatusCode,
    pub(super) headers: HeaderMap,
    pub(super) body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("JSON body: {}", self.body))
    }

    fn csp(&self) -> &str {
        self.headers
            .get(header::CONTENT_SECURITY_POLICY)
            .map(|value| value.to_str().unwrap())
            .unwrap_or("")
    }
}

pub(super) async fn send(
    router: &Router,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    headers: &[(&str, &str)],
    body: &str,
) -> Reply {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router
        .clone()
        .call_oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await;
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = kxed_core::http::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    Reply {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

/// alice 是 acme 的管理员，已登录；返回 router 与会话 Cookie。
pub(super) async fn signed_in() -> (RunningPluginHarness, Router, String) {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let accounts = plugin().with_panels(move |ready| {
        Panel::new("admin", "/t/{tenant}", ready.accounts())
            .tenant_parameter("tenant")
            .frontend_page(|| Editor)
            .frontend_page(|| Locked)
            .frontend_page(|| Board)
            .frontend_page(|| LockedBoard)
            .theme(PanelTheme::new().token("--kxed-surface", "#123456"))
            .register(&runtime)?;
        Ok(())
    });
    let running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(livecell)
        .bundle(accounts)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let fly = running
        .require_state::<crate::livecell::FlyAccounts>()
        .unwrap();
    let admin = fly.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let alice = admin
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "admin")
        .await
        .unwrap();
    let mut browser = super::support::Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let login = browser.get("/account/login").await;
    browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", PASSWORD)],
        )
        .await;
    let cookie = browser.cookie.clone().expect("signed in");
    (running, browser.router, cookie)
}

#[tokio::test]
async fn frontend_page_serves_assets_context_and_procedures_under_panel_access() {
    let (mut running, router, cookie) = signed_in().await;
    let cookie = Some(cookie.as_str());
    let html = [("accept", "text/html,application/xhtml+xml")];

    let anonymous = send(&router, "GET", "/t/acme/editor/42", None, &html, "").await;
    assert!(anonymous.status.is_redirection(), "{}", anonymous.status);
    let location = anonymous.headers[header::LOCATION].to_str().unwrap();
    assert!(location.starts_with("/account/login"), "{location}");
    for path in [
        "/t/acme/editor/42/__frontend/",
        "/t/acme/editor/42/__frontend/__context",
    ] {
        let refused = send(&router, "GET", path, None, &[], "").await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{path}");
    }

    let page = send(&router, "GET", "/t/acme/editor/42", cookie, &html, "").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(
        page.body.contains("src=\"/t/acme/editor/42/__frontend/\""),
        "{}",
        page.body
    );
    assert!(
        page.csp().contains("frame-ancestors 'none'"),
        "{}",
        page.csp()
    );

    let index = send(
        &router,
        "GET",
        "/t/acme/editor/42/__frontend/",
        cookie,
        &[],
        "",
    )
    .await;
    assert_eq!(index.status, StatusCode::OK, "{}", index.body);
    assert_eq!(index.body.as_bytes(), INDEX);
    assert!(
        index.csp().contains("frame-ancestors 'self'"),
        "{}",
        index.csp()
    );
    assert!(
        index
            .csp()
            .contains("frame-src 'self' https://preview.example.com"),
        "{}",
        index.csp()
    );
    assert_eq!(index.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let script = send(
        &router,
        "GET",
        "/t/acme/editor/42/__frontend/app.js",
        cookie,
        &[],
        "",
    )
    .await;
    assert_eq!(script.status, StatusCode::OK);
    assert_eq!(script.body.as_bytes(), APP);
    assert!(
        script.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/javascript")
    );
    let deep = send(
        &router,
        "GET",
        "/t/acme/editor/42/__frontend/drafts/7",
        cookie,
        &[],
        "",
    )
    .await;
    assert_eq!(
        deep.body.as_bytes(),
        INDEX,
        "client routes fall back to index.html"
    );
    let missing = send(
        &router,
        "GET",
        "/t/acme/editor/42/__frontend/missing.js",
        cookie,
        &[],
        "",
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.json()["error"], "fly_asset_not_found");

    let context = send(
        &router,
        "GET",
        "/t/acme/editor/42/__frontend/__context?draft=1",
        cookie,
        &[("accept-language", "zh-CN")],
        "",
    )
    .await;
    assert_eq!(context.status, StatusCode::OK, "{}", context.body);
    assert_eq!(context.headers[header::CACHE_CONTROL], "no-store");
    let context = context.json();
    assert_eq!(context["path"], "/t/acme/editor/42");
    assert_eq!(context["params"], json!({"tenant": "acme", "record": "42"}));
    assert_eq!(context["query"], "draft=1");
    assert_eq!(context["viewer"]["tenant"], "acme");
    assert_eq!(context["data"], json!({"record": "42"}));
    let csrf = context["csrf_token"].as_str().unwrap().to_string();
    assert_eq!(csrf.len(), 64);

    let rpc = "/t/acme/editor/42/__frontend/__rpc/lc.fly.frontend_whoami";
    let json_type = ("content-type", "application/json");
    let called = send(
        &router,
        "POST",
        rpc,
        cookie,
        &[json_type, ("x-csrf-token", &csrf)],
        "{}",
    )
    .await;
    assert_eq!(called.status, StatusCode::OK, "{}", called.body);
    assert_eq!(called.json()["tenant"], "acme");
    let forged = "0".repeat(64);
    for headers in [
        vec![json_type],
        vec![json_type, ("x-csrf-token", forged.as_str())],
    ] {
        let refused = send(&router, "POST", rpc, cookie, &headers, "{}").await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
        assert_eq!(refused.json()["error"], "csrf_token_mismatch");
    }
    let unknown = send(
        &router,
        "POST",
        "/t/acme/editor/42/__frontend/__rpc/lc.fly.frontend_absent",
        cookie,
        &[json_type, ("x-csrf-token", &csrf)],
        "{}",
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.body);
    assert_eq!(unknown.json()["status"], 404);

    for path in [
        "/t/acme/locked/__frontend/",
        "/t/acme/locked/__frontend/__context",
        "/t/globex/editor/42/__frontend/",
    ] {
        let denied = send(&router, "GET", path, cookie, &[], "").await;
        assert_eq!(
            denied.status,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            denied.body
        );
        assert_eq!(denied.json()["error"], "fly_frontend_denied", "{path}");
    }
    let denied_rpc = send(
        &router,
        "POST",
        "/t/acme/locked/__frontend/__rpc/lc.fly.frontend_whoami",
        cookie,
        &[json_type, ("x-csrf-token", &csrf)],
        "{}",
    )
    .await;
    assert_eq!(
        denied_rpc.status,
        StatusCode::FORBIDDEN,
        "{}",
        denied_rpc.body
    );
    let locked_page = send(&router, "GET", "/t/acme/locked", cookie, &html, "").await;
    assert_eq!(locked_page.status, StatusCode::FORBIDDEN);
    running.shutdown().await.unwrap();
}

#[test]
fn a_wildcard_frame_source_is_rejected_at_registration() {
    let runtime = kxed_livecell::LivecellRuntime::default();
    struct Wide;
    impl FrontendPage for Wide {
        fn route() -> &'static str {
            "wide"
        }
        fn localized_label(_: &impl PageLanguage) -> String {
            "Wide".to_string()
        }
        fn assets(&self) -> FrontendAssets {
            FrontendAssets::embedded([])
        }
        fn csp(&self) -> FrontendCsp {
            FrontendCsp::new().frame_src(["https://*"])
        }
    }
    struct AllowAll;
    impl kxed_livecell::fly::PanelAccess for AllowAll {
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
            Ok(true)
        }
    }
    let accounts = std::sync::Arc::new(AllowAll);
    let error = Panel::new("admin", "/admin", accounts)
        .frontend_page(|| Wide)
        .register(&runtime)
        .unwrap_err();
    assert!(error.to_string().contains("frame-src"), "{error}");
}

#[test]
fn a_directory_source_never_reads_outside_its_root() {
    let root = std::env::temp_dir().join(format!("kxed-frontend-{}", std::process::id()));
    let site = root.join("site");
    std::fs::create_dir_all(site.join("assets")).unwrap();
    std::fs::write(site.join("index.html"), INDEX).unwrap();
    std::fs::write(site.join("assets/app.js"), APP).unwrap();
    std::fs::write(root.join("secret.txt"), b"secret").unwrap();
    let assets = FrontendAssets::dir(&site);
    assert_eq!(assets.file("").unwrap().bytes.as_ref(), INDEX);
    assert_eq!(assets.file("assets/app.js").unwrap().bytes.as_ref(), APP);
    assert_eq!(assets.spa_file("orders/7").unwrap().bytes.as_ref(), INDEX);
    for escape in [
        "../secret.txt",
        "assets/../../secret.txt",
        "a\\..\\secret.txt",
        "C:/x",
        "/../secret.txt",
    ] {
        assert!(assets.file(escape).is_none(), "{escape}");
        assert!(
            assets
                .spa_file(escape)
                .is_none_or(|file| file.bytes.as_ref() == INDEX),
            "{escape}"
        );
    }
    assert!(assets.spa_file("missing.css").is_none());
    std::fs::remove_dir_all(&root).unwrap();
}
