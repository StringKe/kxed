use super::{catalog, extract_hidden, Work};
use crate::auth::{AuthPlugin, AuthSessions, LoginOptions, LoginPolicy, MemoryAuthStore};
use crate::livecell::fly::tests::service::Directory;
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::http::StatusCode;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::fly::account::{
    AbilityOption, ApiTokenError, ApiTokenService, IssueApiTokenRequest, McpEndpoint,
    McpGuideConfig,
};
use kxed_livecell::fly::Panel;
use kxed_livecell::{Html, Viewer};
use serde_json::json;
use std::sync::Arc;

async fn boot_paused(
    abilities: Vec<AbilityOption>,
    reason: &str,
) -> (RunningPluginHarness, Arc<FlyAccounts>, Browser) {
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory).unwrap());
    let livecell = LivecellPlugin::new();
    Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", || Work)
        .register(&livecell.runtime())
        .unwrap();

    let guide = McpGuideConfig::new()
        .description("Connect MCP clients")
        .endpoint(McpEndpoint::new("gw-hub", "https://hub.example.com/mcp"))
        .prompt_template("Query hub status via MCP");
    let fly = FlyAccountPlugin::new(accounts.clone())
        .with_api_tokens(abilities)
        .with_mcp_guide(guide)
        .with_tokens_card("Extra Guide", Html::text("custom-extra-card-text"))
        .with_token_issuance_paused(reason);
    assert_eq!(fly.token_issuance_paused_reason(), Some(reason.trim()));

    let running = PluginHarness::new()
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
        .plugin(fly)
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    (running, accounts, browser)
}

async fn seed_existing_token(running: &RunningPluginHarness, name: &str) -> String {
    let sessions = running.require_state::<AuthSessions>().unwrap();
    let cookie_id = sessions
        .sessions("alice")
        .await
        .unwrap()
        .into_iter()
        .find(|info| info.kind == crate::auth::AuthKind::Session)
        .expect("alice cookie session")
        .id;
    let record = sessions.load_record(&cookie_id).await.unwrap().unwrap();
    let options = LoginOptions {
        device: name.to_owned(),
        abilities: vec!["legacy:read".to_owned()],
        lifetime_secs: Some(86_400 * 30),
        idle_secs: Some(0),
        policy: LoginPolicy::Concurrent,
        remember: false,
        ip: None,
        user_agent: None,
    };
    sessions
        .issue_token(record.principal, options)
        .await
        .unwrap()
        .session
        .id
}

async fn cookie_viewer(running: &RunningPluginHarness) -> Viewer {
    let sessions = running.require_state::<AuthSessions>().unwrap();
    let cookie_id = sessions
        .sessions("alice")
        .await
        .unwrap()
        .into_iter()
        .find(|info| info.kind == crate::auth::AuthKind::Session)
        .expect("alice cookie session")
        .id;
    Viewer::authenticated("alice")
        .with_guard("user")
        .with_tenant("alpha")
        .with_auth_session(cookie_id)
}

#[tokio::test]
async fn paused_mode_with_empty_catalog_blocks_issuance_and_keeps_list_and_revoke() {
    let reason = "暂未开放业务 MCP，个人令牌签发已暂停";
    let (mut running, accounts, mut browser) = boot_paused(Vec::new(), reason).await;
    assert_eq!(accounts.token_issuance_paused_reason(), Some(reason));

    browser.login().await;
    let profile = browser.get("/account/profile").await;
    browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    let existing_id = seed_existing_token(&running, "Legacy Bot").await;

    let zh_page = browser.get_in("/account/tokens", "zh-CN").await;
    assert_eq!(zh_page.status, StatusCode::OK);
    let zh_body = zh_page
        .html
        .split_once("<body")
        .map_or(zh_page.html.as_str(), |(_, rest)| rest);
    assert!(zh_body.contains("API 令牌签发已暂停"), "{zh_body}");
    assert!(zh_body.contains(reason), "{zh_body}");
    assert!(!zh_body.contains("kxed-fly-pat-form"), "{zh_body}");
    assert!(!zh_body.contains("id=\"kxed-fly-pat-name\""), "{zh_body}");
    assert!(!zh_body.contains("kxed-fly-pat-abilities"), "{zh_body}");
    assert!(
        !zh_body.contains("https://hub.example.com/mcp"),
        "{zh_body}"
    );
    assert!(!zh_body.contains("custom-extra-card-text"), "{zh_body}");
    assert!(zh_body.contains("有效 API 令牌"), "{zh_body}");
    assert!(zh_body.contains("Legacy Bot"), "{zh_body}");
    assert!(zh_body.contains("/account/tokens/revoke"), "{zh_body}");

    let csrf = zh_page.csrf();
    let blocked = browser
        .post(
            "/account/tokens",
            &csrf,
            &[("name", "Wildcard Attempt"), ("expires_in_days", "30")],
        )
        .await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN, "{}", blocked.html);
    assert!(blocked.html.contains(reason), "{}", blocked.html);
    assert!(!blocked.html.contains("kxt2_"), "{}", blocked.html);

    let viewer = cookie_viewer(&running).await;
    for abilities in [Vec::new(), vec!["*".to_owned()]] {
        let res = accounts
            .issue(
                &viewer,
                IssueApiTokenRequest {
                    name: "Direct Service Attempt".to_owned(),
                    abilities,
                    expires_in_days: 7,
                },
            )
            .await;
        assert_eq!(res, Err(ApiTokenError::IssuancePaused));
    }

    let listed = accounts.list(&viewer).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, existing_id);

    let token_id = extract_hidden(&zh_page.html, "token_id");
    assert_eq!(token_id, existing_id);
    let revoked = browser
        .post("/account/tokens/revoke", &csrf, &[("token_id", &token_id)])
        .await;
    assert_eq!(revoked.status, StatusCode::SEE_OTHER);
    assert!(accounts.list(&viewer).await.unwrap().is_empty());

    let after_revoke = browser.get_in("/account/tokens", "zh-CN").await;
    assert_eq!(after_revoke.status, StatusCode::OK);
    assert!(
        !after_revoke.html.contains("#kxed-fly-pat-name"),
        "paused empty state must not link to hidden form: {}",
        after_revoke.html
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn paused_mode_with_non_empty_catalog_and_blank_reason_blocks_all_issuance() {
    let (mut running, accounts, mut browser) = boot_paused(catalog(), "   ").await;
    assert_eq!(accounts.token_issuance_paused_reason(), Some(""));

    browser.login().await;
    let profile = browser.get("/account/profile").await;
    browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    let seeded_id = seed_existing_token(&running, "Old Service Token").await;

    let en_page = browser.get_in("/account/tokens", "en").await;
    assert_eq!(en_page.status, StatusCode::OK);
    let en_body = en_page
        .html
        .split_once("<body")
        .map_or(en_page.html.as_str(), |(_, rest)| rest);
    assert!(
        en_body.contains("API token issuance is paused"),
        "{en_body}"
    );
    assert!(
        en_body.contains(
            "Personal API token issuance is currently paused; existing tokens can still be viewed and revoked"
        ),
        "{en_body}"
    );
    assert!(!en_body.contains("kxed-fly-pat-form"), "{en_body}");
    assert!(!en_body.contains("kxed-fly-pat-abilities"), "{en_body}");
    assert!(
        !en_body.contains("https://hub.example.com/mcp"),
        "{en_body}"
    );
    assert!(!en_body.contains("custom-extra-card-text"), "{en_body}");
    assert!(
        en_page.html.contains("Old Service Token"),
        "{}",
        en_page.html
    );

    let csrf = en_page.csrf();
    let blocked = browser
        .post(
            "/account/tokens",
            &csrf,
            &[
                ("name", "Catalog Attempt"),
                ("abilities", "reports:read"),
                ("expires_in_days", "7"),
            ],
        )
        .await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN, "{}", blocked.html);
    assert!(!blocked.html.contains("kxt2_"), "{}", blocked.html);

    let viewer = cookie_viewer(&running).await;
    let service_err = accounts
        .issue(
            &viewer,
            IssueApiTokenRequest {
                name: "Catalog Service Attempt".to_owned(),
                abilities: vec!["reports:read".to_owned()],
                expires_in_days: 7,
            },
        )
        .await;
    assert_eq!(service_err, Err(ApiTokenError::IssuancePaused));

    accounts.revoke(&viewer, &seeded_id).await.unwrap();
    assert!(accounts.list(&viewer).await.unwrap().is_empty());

    running.shutdown().await.unwrap();
}

#[test]
fn plugin_builders_expose_token_issuance_paused_reason() {
    let directory = Arc::new(Directory::default());
    let accounts = FlyAccounts::new("/account", "/admin", directory.clone())
        .unwrap()
        .with_token_issuance_paused("  paused on accounts  ");
    assert_eq!(
        accounts.token_issuance_paused_reason(),
        Some("paused on accounts")
    );

    let spoke = FlyAccountPlugin::stateless_spoke("/account", "/admin")
        .unwrap()
        .with_token_issuance_paused("paused on spoke");
    assert_eq!(
        spoke.token_issuance_paused_reason(),
        Some("paused on spoke")
    );

    #[cfg(feature = "livecell-fly-seaorm")]
    {
        let db_accounts = Arc::new(FlyAccounts::new("/account", "/admin", directory).unwrap());
        let db_plugin = FlyAccountPlugin::database(db_accounts)
            .with_token_issuance_paused("paused on database");
        assert_eq!(
            db_plugin.token_issuance_paused_reason(),
            Some("paused on database")
        );
    }
}
