use super::{boot, catalog, extract_token, protected_reports, Work};
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::fly::tests::service::Directory;
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::account::AbilityOption;
use kxed_livecell::fly::{Panel, PanelAccess};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

#[tokio::test]
async fn pat_rejects_empty_abilities_with_catalog_and_allows_full_access_when_catalog_empty() {
    // 1) 非空目录不勾选 abilities -> 返回 422 校验错误，禁止静默签发全权令牌（"*"）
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
    let rejected = browser
        .post(
            "/account/tokens",
            &csrf,
            &[("name", "Full Access CLI"), ("expires_in_days", "30")],
        )
        .await;
    assert_eq!(
        rejected.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        rejected.html
    );
    assert!(
        rejected.html.contains("Select at least one ability"),
        "{}",
        rejected.html
    );
    assert!(
        !rejected.html.contains("kxt2_"),
        "must not issue a token when catalog is non-empty and abilities are empty: {}",
        rejected.html
    );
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
    let req = Request::get("/api/reports")
        .header(header::AUTHORIZATION, format!("Bearer {plain_zh}"))
        .body(Body::empty())
        .unwrap();
    let status = empty_browser
        .router
        .clone()
        .oneshot(req)
        .await
        .unwrap()
        .status();
    assert_eq!(
        status,
        StatusCode::OK,
        "empty-catalog token must grant full access"
    );
    assert!(
        !issued_zh.html.contains("<th>Abilities</th>")
            && !issued_zh.html.contains("<th>权限范围</th>"),
        "empty catalog mode must omit redundant Abilities column: {}",
        issued_zh.html
    );
    assert!(
        issued_zh
            .html
            .contains("data-livecell-local-time=\"datetime\"")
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
                .with_render_hook(
                    crate::livecell::fly::AccountHook::FormAfter,
                    kxed_livecell::hooks::HookScope::AccountPage(
                        crate::livecell::fly::AccountPageKind::Login,
                    ),
                    |_ctx| async {
                        use kxed_livecell::elements::ToHtml;
                        Some(
                            kxed_livecell::elements::HtmlA::new()
                                .class("kxed-button kxed-color-default")
                                .href("/auth/telegram")
                                .child(kxed_livecell::Html::text("使用 Telegram 登录"))
                                .to_html(),
                        )
                    },
                )
                .with_render_hook(
                    crate::livecell::fly::AccountHook::PageAfter,
                    kxed_livecell::hooks::HookScope::AccountPage(
                        crate::livecell::fly::AccountPageKind::Tokens,
                    ),
                    |_ctx| async { Some(kxed_livecell::Html::text("custom-tokens-slot-content")) },
                )
                .with_page_override(
                    crate::livecell::fly::AccountPageKind::Profile,
                    |ctx, page| async move {
                        use kxed_livecell::elements::ToHtml;
                        let subject = ctx
                            .viewer()
                            .and_then(|v| v.subject())
                            .unwrap_or_default()
                            .to_owned();
                        let card = kxed_livecell::elements::HtmlSection::new()
                            .class("kxed-account-group")
                            .child(
                                kxed_livecell::elements::HtmlH2::new()
                                    .class("kxed-account-group-title")
                                    .child(kxed_livecell::Html::text("Telegram 绑定")),
                            )
                            .child(kxed_livecell::elements::HtmlP::new().child(
                                kxed_livecell::Html::text(&format!(
                                    "当前用户 {subject} 可前往绑定"
                                )),
                            ))
                            .child(
                                kxed_livecell::elements::HtmlA::new()
                                    .class("kxed-button kxed-color-default")
                                    .href("/account/telegram")
                                    .child(kxed_livecell::Html::text("前往绑定")),
                            )
                            .to_html();
                        crate::livecell::fly::AccountPageOutcome::page(
                            page.card("Telegram 绑定", card),
                        )
                    },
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
    let login = browser.get_in("/account/login", "zh-CN").await;
    assert_eq!(login.status, StatusCode::OK);
    assert!(login.html.contains("href=\"/auth/telegram\""));
    assert!(login.html.contains("使用 Telegram 登录"));

    browser.login().await;

    let profile = browser.get_in("/account/profile", "zh-CN").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(
        !profile.html.contains("class=\"kxed-account-user\""),
        "profile page should not render redundant user strip"
    );
    assert!(profile.html.contains("个人资料"));
    assert!(profile.html.contains("基本信息"));
    assert!(profile.html.contains("Telegram 绑定"));
    assert!(profile.html.contains("可前往绑定"));
    assert!(profile.html.contains("href=\"/account/telegram\""));
    assert!(profile.html.contains("前往绑定"));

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
