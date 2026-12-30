use super::service::Directory;
use super::support::Browser;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::LivecellPlugin;
use crate::livecell::fly::{
    AccountHook, AccountPageKind, AccountPageOutcome, AsyncAccountHookRegistry, FlyAccountPlugin,
    FlyAccounts, OverrideHookMode,
};
use crate::session::SessionPlugin;
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::response::IntoResponse;
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::account::{AccountForm, AccountInput};
use kxed_livecell::hooks::{
    HookAmbient, HookScope, RenderHookRegistration, RenderHookRegistry, RenderHookRuntime,
};
use kxed_livecell::{Locale, RenderCtx};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn async_and_sync_hooks_merge_by_weight_and_seq() {
    let mut async_reg = AsyncAccountHookRegistry::new();
    async_reg.register(
        AccountHook::FormAfter,
        HookScope::AccountPage(AccountPageKind::Login),
        0,
        |_ctx| async { Some("[async-w0]") },
    );
    async_reg.register(
        AccountHook::FormAfter,
        HookScope::AccountPage(AccountPageKind::Login),
        20,
        |_ctx| async { Some("[async-w20]") },
    );

    let mut sync_reg = RenderHookRegistry::new();
    sync_reg.add(
        RenderHookRegistration::new(AccountHook::FormAfter, |_, sink| {
            sink.buf.push_static("[sync-w-10]");
        })
        .scope(HookScope::AccountPage(AccountPageKind::Login))
        .weight(-10),
    );
    sync_reg.add(
        RenderHookRegistration::new(AccountHook::FormAfter, |_, sink| {
            sink.buf.push_static("[sync-w10]");
        })
        .scope(HookScope::AccountPage(AccountPageKind::Login))
        .weight(10),
    );

    let ambient = HookAmbient::new()
        .with_account_page(AccountPageKind::Login)
        .with_route_path("/account/login");
    let page_ctx =
        crate::livecell::fly::AccountPageCtx::new(Arc::from("/account"), None, "en", "csrf", None);
    let pre = async_reg.pre_render(&ambient, &page_ctx).await;
    let runtime = RenderHookRuntime::new(&sync_reg, ambient).with_pre_rendered(&pre);
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let (html, _) = ctx.render_hook_string(
        AccountHook::FormAfter,
        kxed_livecell::hooks::HookPayload::Account {
            base: "/account",
            csrf: "csrf",
        },
    );
    assert_eq!(html, "[sync-w-10][async-w0][sync-w10][async-w20]");
}

#[tokio::test]
async fn async_hook_form_card_matches_sync_hook_card() {
    fn form() -> AccountForm {
        AccountForm::new("/account/username", "Save")
            .heading("Username")
            .input(
                AccountInput::current_password("current_password", "Password")
                    .required()
                    .min_length(3),
            )
    }
    let mut async_reg = AsyncAccountHookRegistry::new();
    async_reg.register(
        AccountHook::PageAfter,
        HookScope::AccountPage(AccountPageKind::Profile),
        0,
        |ctx| async move { Some(ctx.form_card("username", form())) },
    );
    let mut sync_reg = RenderHookRegistry::new();
    sync_reg.add(RenderHookRegistration::new(
        AccountHook::PageAfter,
        |hook, sink| form().render_card_to("username", hook, sink),
    ));

    let ambient = HookAmbient::new().with_account_page(AccountPageKind::Profile);
    let page_ctx = crate::livecell::fly::AccountPageCtx::new(
        Arc::from("/account"),
        None,
        "zh-CN",
        "csrf-9",
        None,
    );
    let pre = async_reg.pre_render(&ambient, &page_ctx).await;

    let zh = Locale::parse("zh-CN").unwrap();
    let runtime = RenderHookRuntime::new(&sync_reg, ambient);
    let ctx = RenderCtx::new("test", 0)
        .with_locale(&zh, None)
        .with_hook_runtime(runtime);
    let (sync_html, _) = ctx.render_hook_string(
        AccountHook::PageAfter,
        kxed_livecell::hooks::HookPayload::Account {
            base: "/account",
            csrf: "csrf-9",
        },
    );
    assert!(
        sync_html.contains("data-section=\"username\""),
        "{sync_html}"
    );
    assert_eq!(pre[0].html, sync_html);
}

#[tokio::test]
async fn override_bypass_and_response_skip_async_hooks_completely() {
    let async_calls = Arc::new(AtomicUsize::new(0));
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin", directory).unwrap());

    let calls_bypass = async_calls.clone();
    let calls_resp = async_calls.clone();
    let mut app =
        PluginHarness::new()
            .config_override("audit.actor_id_type", "varchar")
            .config_override("auth.default_policy", "required")
            .config_override("i18n.supported", json!(["en", "zh-CN"]))
            .plugin(SessionPlugin::new())
            .plugin(
                AuthPlugin::new()
                    .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                    .with_sessions(),
            )
            .plugin(
                FlyAccountPlugin::new(accounts.clone())
                    .with_render_hook(
                        AccountHook::FormAfter,
                        HookScope::AccountPage(AccountPageKind::Login),
                        move |_ctx| {
                            let calls = calls_bypass.clone();
                            async move {
                                calls.fetch_add(1, Ordering::SeqCst);
                                Some("[should-not-run-login]")
                            }
                        },
                    )
                    .with_render_hook(
                        AccountHook::PageBefore,
                        HookScope::AccountPage(AccountPageKind::Logout),
                        move |_ctx| {
                            let calls = calls_resp.clone();
                            async move {
                                calls.fetch_add(1, Ordering::SeqCst);
                                Some("[should-not-run-logout]")
                            }
                        },
                    )
                    .with_page_override_with(
                        AccountPageKind::Login,
                        OverrideHookMode::BypassHooks,
                        |_ctx, page| async move {
                            AccountPageOutcome::page(page.child("[bypass-login]"))
                        },
                    )
                    .with_page_override(AccountPageKind::Logout, |_ctx, _page| async move {
                        AccountPageOutcome::response(
                            (StatusCode::OK, "custom-logout-response").into_response(),
                        )
                    }),
            )
            .plugin(LivecellPlugin::new())
            .boot_http(Router::new(), None)
            .await
            .unwrap();

    let mut browser = Browser {
        router: app.http().unwrap(),
        cookie: None,
    };

    // BypassHooks：override 生效且异步 hook 从未执行
    let login = browser.get("/account/login").await;
    assert_eq!(login.status, StatusCode::OK);
    assert!(login.html.contains("[bypass-login]"), "{}", login.html);
    assert!(
        !login.html.contains("[should-not-run-login]"),
        "{}",
        login.html
    );
    assert_eq!(async_calls.load(Ordering::SeqCst), 0);

    // Response override：先执行 override 直接返回 Response，异步 hook 从未执行
    browser.login().await;
    let logout = browser.get("/account/logout").await;
    assert_eq!(logout.status, StatusCode::OK);
    assert_eq!(logout.html, "custom-logout-response");
    assert_eq!(async_calls.load(Ordering::SeqCst), 0);
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn login_and_logout_pages_render_orthogonal_account_hooks_in_sync_and_async_order() {
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin", directory).unwrap());

    let mut app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_sync_render_hook(
                    RenderHookRegistration::new(AccountHook::FormBefore, |_, sink| {
                        sink.buf.push_static("[sync-login-form-before]");
                    })
                    .scope(HookScope::AccountPage(AccountPageKind::Login))
                    .weight(-5),
                )
                .with_render_hook_weighted(
                    AccountHook::FormBefore,
                    HookScope::AccountPage(AccountPageKind::Login),
                    5,
                    |_ctx| async { Some("[async-login-form-before]") },
                )
                .with_render_hook(
                    AccountHook::FormAfter,
                    HookScope::AccountPage(AccountPageKind::Logout),
                    |_ctx| async { Some("[async-logout-form-after]") },
                ),
        )
        .plugin(LivecellPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let mut browser = Browser {
        router: app.http().unwrap(),
        cookie: None,
    };

    let login = browser.get("/account/login").await;
    assert_eq!(login.status, StatusCode::OK);
    let s_pos = login
        .html
        .find("[sync-login-form-before]")
        .expect("sync FormBefore");
    let a_pos = login
        .html
        .find("[async-login-form-before]")
        .expect("async FormBefore");
    let form_pos = login.html.find("<form ").expect("login form");
    assert!(s_pos < a_pos && a_pos < form_pos, "{}", login.html);
    assert!(!login.html.contains("[async-logout-form-after]"));

    browser.login().await;
    let logout = browser.get("/account/logout").await;
    assert_eq!(logout.status, StatusCode::OK);
    assert!(
        logout.html.contains("[async-logout-form-after]"),
        "{}",
        logout.html
    );
    assert!(!logout.html.contains("[sync-login-form-before]"));
    app.shutdown().await.unwrap();
}
