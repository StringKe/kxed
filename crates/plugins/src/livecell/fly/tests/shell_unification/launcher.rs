use super::{AllowAllAuthorizer, Work, body_html};
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::fly::tests::service::Directory;
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::Panel;
use kxed_livecell::sdui::Brand;
use std::sync::Arc;

#[tokio::test]
async fn account_app_layout_renders_launcher_trigger_for_host_panel_and_standalone_fallback() {
    // 1) 宿主 Panel 命中路径（PanelFrame::render_app_page）：通过 FlyAccountPlugin::with_app_launcher 透传到 /account/* AppLayout 顶栏。
    let directory = Arc::new(Directory::default());
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/admin", directory).expect("valid accounts"));
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();

    let mut host_app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_authorizer(Arc::new(AllowAllAuthorizer))
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_app_launcher("https://hub.example.com/apps")
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("admin", "/admin", accounts)
                        .brand(Brand::make("Acme Admin").url("/admin"))
                        .page("", "Workbench", || Work)
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot host panel launcher app");

    let mut host_browser = Browser {
        router: host_app.http().expect("host http router"),
        cookie: None,
    };
    host_browser.login().await;
    for path in ["/account/profile", "/account/sessions"] {
        let reply = host_browser.get(path).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.html);
        let body = body_html(&reply.html);
        assert!(
            body.contains("data-kxed-layout=\"app\"")
                && body.contains("kxed-launcher-trigger")
                && body.contains("href=\"https://hub.example.com/apps\""),
            "host panel {path} AppLayout must render 9-dot launcher trigger: {body}"
        );
    }
    host_app.shutdown().await.unwrap();

    // 2) 无 Panel 降级路径（pages.rs）：FlyAccounts::with_app_launcher 直接注入独立 AppLayout 顶栏。
    let standalone_dir = Arc::new(Directory::default());
    let standalone_accounts = Arc::new(
        FlyAccounts::new("/account", "/admin", standalone_dir)
            .expect("valid standalone accounts")
            .with_app_launcher("https://hub.example.com/standalone"),
    );

    let mut standalone_app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(
                    MemoryAuthStore::new(64).unwrap(),
                    standalone_accounts.clone(),
                )
                .with_authorizer(Arc::new(AllowAllAuthorizer))
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(standalone_accounts.clone()))
        .plugin(LivecellPlugin::new())
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot standalone launcher app");

    let mut standalone_browser = Browser {
        router: standalone_app.http().expect("standalone http router"),
        cookie: None,
    };
    standalone_browser.login().await;
    let reply = standalone_browser.get("/account/profile").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.html);
    let body = body_html(&reply.html);
    assert!(
        body.contains("data-kxed-layout=\"app\"")
            && body.contains("kxed-launcher-trigger")
            && body.contains("href=\"https://hub.example.com/standalone\""),
        "standalone /account/profile AppLayout must render 9-dot launcher trigger: {body}"
    );
    standalone_app.shutdown().await.unwrap();
}
