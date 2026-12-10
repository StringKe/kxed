//! 账户中心个人 API Token（PAT）原生 HTTP 端到端集成测试：默认关闭零影响、CSRF 防护、白名单校验、一次性明文与刷新不泄露、真 Bearer Token 调受保护接口与吊销后立即 401、防自毁 Cookie 会话以及 AuthObserver 审计事件。

use super::service::Directory;
use super::support::Browser;
use crate::auth::{AuthEvent, AuthObserver, AuthPlugin, AuthSessions, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::body::Body;
use axum::extract::Extension;
use axum::http::{header, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
use kxed_core::{AppCtx, AppErr, RequestContext};
use kxed_livecell::fly::account::{AbilityOption, ApiTokenError, ApiTokenService};
use kxed_livecell::fly::{Panel, PanelAccess};
use kxed_livecell::{Html, LiveComponent, RenderCtx, Viewer};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::mpsc;
use tower::ServiceExt;

struct Work;

impl LiveComponent for Work {
    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("Workbench")
    }
}

struct EventRecorder(mpsc::UnboundedSender<(String, String, Option<String>)>);

impl AuthObserver for EventRecorder {
    async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr> {
        let detail = match event {
            AuthEvent::TokenIssued { device, .. } => Some(device.clone()),
            AuthEvent::Revoked { revoked, .. } => Some(revoked.to_string()),
            _ => None,
        };
        let _ = self.0.send((
            event.action().to_owned(),
            event.actor().id().unwrap_or_default().to_owned(),
            detail,
        ));
        Ok(())
    }
}

type EventStream = mpsc::UnboundedReceiver<(String, String, Option<String>)>;

async fn recv_event(events: &mut EventStream) -> (String, String, Option<String>) {
    tokio::time::timeout(EVENT_LIMIT, events.recv())
        .await
        .expect("auth event within EVENT_LIMIT")
        .expect("observer channel open")
}

fn catalog() -> Vec<AbilityOption> {
    vec![
        AbilityOption::new("reports:read", "Read reports", "Read aggregated reports"),
        AbilityOption::new("events:write", "Write events", "Send ingestion events"),
    ]
}

async fn require_ability(
    ctx: AppCtx,
    request: RequestContext,
    ability: &'static str,
) -> Result<&'static str, AppErr> {
    let identity = request.identity().ok_or_else(AppErr::unauthorized)?;
    let sessions = ctx.require_state::<AuthSessions>()?;
    if sessions
        .allows(&identity, ability)
        .await
        .map_err(|_| AppErr::unauthorized())?
    {
        Ok("ok")
    } else {
        Err(AppErr::forbidden())
    }
}

async fn protected_reports(
    ctx: AppCtx,
    Extension(req): Extension<RequestContext>,
) -> Result<&'static str, AppErr> {
    require_ability(ctx, req, "reports:read").await
}

async fn protected_admin_delete(
    ctx: AppCtx,
    Extension(req): Extension<RequestContext>,
) -> Result<&'static str, AppErr> {
    require_ability(ctx, req, "admin:delete").await
}

async fn boot(enable_pat: bool) -> (RunningPluginHarness, Arc<FlyAccounts>, Browser, EventStream) {
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory).unwrap());
    let livecell = LivecellPlugin::new();
    let mut panel = Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", || Work);
    if enable_pat {
        panel = panel.with_api_tokens(catalog());
    }
    panel.register(&livecell.runtime()).unwrap();

    let (tx, rx) = mpsc::unbounded_channel();
    let mut fly = FlyAccountPlugin::new(accounts.clone());
    if enable_pat {
        fly = fly.with_api_tokens(catalog());
    }
    let running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions()
                .with_observer(EventRecorder(tx)),
        )
        .plugin(fly)
        .plugin(livecell)
        .boot_http(
            Router::new()
                .route("/api/reports", get(protected_reports))
                .route("/api/admin-delete", get(protected_admin_delete)),
            None,
        )
        .await
        .unwrap();
    let browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    (running, accounts, browser, rx)
}

fn extract_token(html: &str) -> String {
    let marker = "data-livecell-copy=\"";
    let start = html.find(marker).expect("copy button with token") + marker.len();
    let end = html[start..].find('"').expect("closing quote");
    html[start..start + end].to_owned()
}

fn extract_hidden(html: &str, name: &str) -> String {
    let needle = format!("name=\"{name}\"");
    let at = html
        .find(&needle)
        .unwrap_or_else(|| panic!("{name} not in html: {html}"));
    let tag_start = html[..at].rfind('<').unwrap();
    let tag_end = at + html[at..].find('>').unwrap();
    let tag = &html[tag_start..tag_end];
    let val_marker = "value=\"";
    let start = tag.find(val_marker).unwrap() + val_marker.len();
    let end = tag[start..].find('"').unwrap();
    tag[start..start + end].to_owned()
}

#[tokio::test]
async fn pat_routes_and_profile_entry_stay_absent_when_disabled() {
    let (mut running, _, mut browser, _) = boot(false).await;
    browser.login().await;
    let profile = browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(
        !profile.html.contains("/account/tokens"),
        "{}",
        profile.html
    );
    let req = Request::get("/account/tokens")
        .header(header::COOKIE, browser.cookie.as_deref().unwrap())
        .body(Body::empty())
        .unwrap();
    let reply = browser.router.clone().oneshot(req).await.unwrap();
    assert_eq!(reply.status(), StatusCode::NOT_FOUND);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn end_to_end_pat_issue_bearer_auth_whitelist_csrf_audit_and_revoke() {
    let (mut running, accounts, mut browser, mut events) = boot(true).await;

    let anon = browser.get("/account/tokens").await;
    assert_eq!(anon.status, StatusCode::SEE_OTHER);
    assert!(anon.location.as_deref().unwrap().contains("/account/login"));

    browser.login().await;
    let profile = browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(profile.html.contains("/account/tokens"), "{}", profile.html);
    browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;

    let zh_page = browser.get_in("/account/tokens", "zh-CN").await;
    assert_eq!(zh_page.status, StatusCode::OK);
    assert!(zh_page.html.contains("创建 API 令牌") && zh_page.html.contains("暂无有效 API 令牌"));

    let bad_csrf_fields = [
        ("name", "CI"),
        ("abilities", "reports:read"),
        ("expires_in_days", "30"),
    ];
    let bad_csrf = browser
        .post("/account/tokens", "wrong-csrf", &bad_csrf_fields)
        .await;
    assert_eq!(bad_csrf.status, StatusCode::FORBIDDEN);

    let tokens_page = browser.get("/account/tokens").await;
    assert_eq!(tokens_page.status, StatusCode::OK);
    assert!(
        tokens_page.html.contains("<select")
            && tokens_page.html.contains("id=\"kxed-fly-pat-expiry\"")
            && tokens_page.html.contains("class=\"kxed-select\""),
        "{}",
        tokens_page.html
    );
    assert!(tokens_page.html.contains("name=\"expires_in_days\""));
    assert!(tokens_page.html.contains("data-kxed-layout=\"app\""));
    let body = tokens_page
        .html
        .split_once("<body")
        .map_or(tokens_page.html.as_str(), |(_, rest)| rest);
    assert!(!body.contains("kxed-panel-sidebar"));
    assert!(!body.contains("kxed-panel-toggle"));
    assert!(tokens_page.html.contains("runtime.js"));
    assert!(tokens_page.html.contains("alpine-csp.min.js"));
    let csrf = tokens_page.csrf();

    let forged_fields = [
        ("name", "Forged"),
        ("abilities", "admin:delete"),
        ("expires_in_days", "30"),
    ];
    let forged = browser.post("/account/tokens", &csrf, &forged_fields).await;
    assert_eq!(forged.status, StatusCode::UNPROCESSABLE_ENTITY);

    let over_fields = [
        ("name", "TooLongLife"),
        ("abilities", "reports:read"),
        ("expires_in_days", "365"),
    ];
    let over_limit = browser.post("/account/tokens", &csrf, &over_fields).await;
    assert_eq!(over_limit.status, StatusCode::UNPROCESSABLE_ENTITY);

    let issued = browser
        .post(
            "/account/tokens",
            &csrf,
            &[
                ("name", "Analytics Sync"),
                ("abilities", "reports:read"),
                ("abilities", "events:write"),
                ("expires_in_days", "30"),
            ],
        )
        .await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.html);
    let plain_token = extract_token(&issued.html);
    assert!(plain_token.starts_with("kxt2_"), "{plain_token}");
    assert!(issued.html.contains("not be able to see this token again"));

    let refreshed = browser.get("/account/tokens").await;
    assert_eq!(refreshed.status, StatusCode::OK);
    assert!(!refreshed.html.contains(&plain_token), "{}", refreshed.html);
    for text in ["Analytics Sync", "Read reports", "Write events"] {
        assert!(refreshed.html.contains(text));
    }

    let router = browser.router.clone();
    let call_api = |path: &str, token: &str| {
        let router = router.clone();
        let path = path.to_owned();
        let header_value = format!("Bearer {token}");
        async move {
            let req = Request::get(&path)
                .header(header::AUTHORIZATION, header_value)
                .body(Body::empty())
                .unwrap();
            router.oneshot(req).await.unwrap().status()
        }
    };

    assert_eq!(call_api("/api/reports", &plain_token).await, StatusCode::OK);
    assert_eq!(
        call_api("/api/admin-delete", &plain_token).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_api("/t/alpha/work", &plain_token).await,
        StatusCode::FORBIDDEN
    );

    let token_id = extract_hidden(&refreshed.html, "token_id");
    let token_viewer = Viewer::authenticated("alice")
        .with_guard("user")
        .with_tenant("alpha")
        .with_auth_session(token_id.as_str());
    assert_eq!(
        accounts.list(&token_viewer).await,
        Err(ApiTokenError::Denied)
    );

    let sessions = running.require_state::<AuthSessions>().unwrap();
    let cookie_id = sessions
        .sessions("alice")
        .await
        .unwrap()
        .into_iter()
        .find(|info| info.kind == crate::auth::AuthKind::Session)
        .unwrap()
        .id;
    let csrf = refreshed.csrf();
    let p = "/account/tokens/revoke";
    let res = browser.post(p, &csrf, &[("token_id", &cookie_id)]).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_eq!(browser.get("/account/tokens").await.status, StatusCode::OK);

    let res = browser.post(p, &csrf, &[("token_id", &token_id)]).await;
    assert_eq!(res.status, StatusCode::SEE_OTHER);
    assert_eq!(
        call_api("/api/reports", &plain_token).await,
        StatusCode::UNAUTHORIZED
    );

    let mut recorded = Vec::new();
    for _ in 0..3 {
        recorded.push(recv_event(&mut events).await);
    }
    let has = |action: &str, detail: &str| {
        recorded
            .iter()
            .any(|(a, actor, d)| a == action && actor == "alice" && d.as_deref() == Some(detail))
    };
    assert!(has("token_issued", "Analytics Sync"), "{recorded:?}");
    assert!(has("revoke", "1"), "{recorded:?}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn pat_supports_issuing_full_access_token_without_selecting_abilities() {
    // 1) 非空目录不勾选 abilities -> 默认全权令牌（"*"）
    let (mut running, _, mut browser, _) = boot(true).await;
    browser.login().await;
    let profile = browser.get("/account/profile").await;
    browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;

    let tokens_page = browser.get("/account/tokens").await;
    assert_eq!(tokens_page.status, StatusCode::OK);
    assert!(
        tokens_page.html.contains("kxed-brand")
            && tokens_page.html.contains("aria-current=\"page\"")
            && tokens_page.html.contains("href=\"/account/tokens\""),
        "{}",
        tokens_page.html
    );
    assert_eq!(
        tokens_page.html.matches("aria-current=\"page\"").count(),
        1,
        "tokens page must highlight exactly one active sub-navigation item: {}",
        tokens_page.html
    );
    let csrf = tokens_page.csrf();
    let issued = browser
        .post(
            "/account/tokens",
            &csrf,
            &[("name", "Full Access CLI"), ("expires_in_days", "30")],
        )
        .await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.html);
    let plain = extract_token(&issued.html);
    assert!(plain.starts_with("kxt2_"), "{plain}");
    assert!(issued.html.contains(".kxed-badge {"), "{}", issued.html);
    assert!(issued.html.contains("Full access"), "{}", issued.html);

    let router = browser.router.clone();
    for path in ["/api/reports", "/api/admin-delete"] {
        let req = Request::get(path)
            .header(header::AUTHORIZATION, format!("Bearer {plain}"))
            .body(Body::empty())
            .unwrap();
        let status = router.clone().oneshot(req).await.unwrap().status();
        assert_eq!(status, StatusCode::OK, "{path}");
    }
    running.shutdown().await.unwrap();

    // 2) 空目录模式：不配置 abilities，表单不显示空 fieldset，仅填名称即可签发全权令牌
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory).unwrap());
    let livecell = LivecellPlugin::new();
    Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", || Work)
        .with_api_tokens(Vec::new())
        .register(&livecell.runtime())
        .unwrap();
    let mut empty_catalog_app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts.clone()).with_api_tokens(Vec::new()))
        .plugin(livecell)
        .boot_http(
            Router::new().route("/api/reports", get(protected_reports)),
            None,
        )
        .await
        .unwrap();
    let mut empty_browser = Browser {
        router: empty_catalog_app.http().unwrap(),
        cookie: None,
    };
    empty_browser.login().await;
    let zh_page = empty_browser.get_in("/account/tokens", "zh-CN").await;
    assert_eq!(zh_page.status, StatusCode::OK);
    assert!(!zh_page.html.contains("<fieldset"), "{}", zh_page.html);
    assert!(
        zh_page.html.contains("完整访问权限") && !zh_page.html.contains("按最小权限创建"),
        "empty catalog mode must not show least-privilege subheading: {}",
        zh_page.html
    );
    let issued_zh = empty_browser
        .post(
            "/account/tokens",
            &zh_page.csrf(),
            &[("name", "本地工具"), ("expires_in_days", "30")],
        )
        .await;
    assert_eq!(issued_zh.status, StatusCode::OK, "{}", issued_zh.html);
    let plain_zh = extract_token(&issued_zh.html);
    assert!(plain_zh.starts_with("kxt2_"), "{plain_zh}");
    assert!(
        !issued_zh.html.contains("<th>Abilities</th>")
            && !issued_zh.html.contains("<th>权限范围</th>"),
        "empty catalog mode must omit redundant Abilities column: {}",
        issued_zh.html
    );
    assert!(
        issued_zh.html.contains("data-livecell-local-time=\"datetime\"")
            && !issued_zh.html.contains(" UTC</time>"),
        "token timestamps must use local-time hook without hardcoded UTC text: {}",
        issued_zh.html
    );
    empty_catalog_app.shutdown().await.unwrap();
}

#[tokio::test]
async fn topbar_account_menu_includes_tokens_url_when_fly_accounts_enables_api_tokens() {
    // 1) 仅在 FlyAccountPlugin 启用 with_api_tokens（不单独调 Panel::with_api_tokens）时，
    //    PanelAccess::account_tokens_url 应自动回退到 /account/tokens 并出现在顶栏用户菜单中。
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory).unwrap());
    let livecell = LivecellPlugin::new();
    Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", || Work)
        .register(&livecell.runtime())
        .unwrap();
    let mut enabled_app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts.clone()).with_api_tokens(catalog()))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    assert_eq!(
        accounts.account_tokens_url().as_deref(),
        Some("/account/tokens")
    );
    let mut browser = Browser {
        router: enabled_app.http().unwrap(),
        cookie: None,
    };
    browser.login().await;
    let work_page = browser.get_in("/t/alpha/work", "zh-CN").await;
    assert_eq!(work_page.status, StatusCode::OK);
    assert!(
        work_page
            .html
            .contains("href=\"/account/tokens?return_to=%2Ft%2Falpha%2Fwork\""),
        "enabled api_tokens should expose /account/tokens in topbar user menu: {}",
        work_page.html
    );
    enabled_app.shutdown().await.unwrap();

    // 2) 未启用 with_api_tokens 时 account_tokens_url 返回 None，顶栏不出现 /account/tokens。
    let (mut disabled_app, disabled_accounts, mut disabled_browser, _) = boot(false).await;
    assert_eq!(disabled_accounts.account_tokens_url(), None);
    disabled_browser.login().await;
    let work_disabled = disabled_browser.get_in("/t/alpha/work", "zh-CN").await;
    assert_eq!(work_disabled.status, StatusCode::OK);
    assert!(
        !work_disabled.html.contains("/account/tokens"),
        "disabled api_tokens must not expose /account/tokens in topbar user menu: {}",
        work_disabled.html
    );
    disabled_app.shutdown().await.unwrap();
}

#[tokio::test]
async fn account_pages_omit_redundant_user_strip_and_tokens_supports_groups_and_mcp_guide() {
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory).unwrap());
    let livecell = LivecellPlugin::new();
    Panel::new("ops", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", || Work)
        .register(&livecell.runtime())
        .unwrap();
    let abilities = vec![
        AbilityOption::new("hub:read", "查看员工", "读取员工与分组列表").group("GW Hub"),
        AbilityOption::new("hub:write", "编辑员工", "修改员工角色").group("GW Hub"),
        AbilityOption::new("attr:read", "查看归因", "读取回传日志").group("GW Attr"),
    ];
    let guide = kxed_livecell::fly::account::McpGuideConfig::new()
        .description("使用个人 API 令牌接入各应用 MCP 服务。")
        .endpoint(
            kxed_livecell::fly::account::McpEndpoint::new("gw-hub", "https://hub.example.com/mcp")
                .description("平台权限中心"),
        )
        .prompt_template("请通过 MCP 查询平台状态。");
    let mut app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_api_tokens(abilities)
                .with_mcp_guide(guide)
                .with_tokens_card(
                    "自定义接入卡片",
                    kxed_livecell::Html::text("custom-tokens-slot-content"),
                ),
        )
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let mut browser = Browser {
        router: app.http().unwrap(),
        cookie: None,
    };
    browser.login().await;

    let profile = browser.get_in("/account/profile", "zh-CN").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(
        !profile.html.contains("class=\"kxed-account-user\""),
        "profile page should not render redundant user strip"
    );
    assert!(profile.html.contains("个人资料"));
    assert!(profile.html.contains("基本信息"));

    let sessions = browser.get_in("/account/sessions", "zh-CN").await;
    assert_eq!(sessions.status, StatusCode::OK);
    assert!(
        !sessions.html.contains("class=\"kxed-account-user\""),
        "sessions page should not render redundant user strip"
    );

    let tokens = browser.get_in("/account/tokens", "zh-CN").await;
    assert_eq!(tokens.status, StatusCode::OK);
    assert!(
        !tokens.html.contains("class=\"kxed-account-user\""),
        "tokens page should not render redundant user strip"
    );
    assert!(tokens.html.contains("kxed-fly-pat-ability-group"));
    assert!(tokens.html.contains("kxed-fly-pat-ability-grid"));
    assert!(tokens.html.contains("kxed-fly-pat-ability-code"));
    assert!(tokens.html.contains("data-kxed-pat-group-toggle=\"true\""));
    assert!(tokens.html.contains("GW Hub"));
    assert!(tokens.html.contains("GW Attr"));
    assert!(tokens.html.contains("AI / MCP 接入指南"));
    assert!(tokens.html.contains("https://hub.example.com/mcp"));
    assert!(tokens.html.contains("mcpServers"));
    assert!(tokens.html.contains("请通过 MCP 查询平台状态。"));
    assert!(tokens.html.contains("custom-tokens-slot-content"));

    app.shutdown().await.unwrap();
}
