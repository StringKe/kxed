use super::seaorm::{Migrator, PASSWORD, TOTP_KEY};
use super::sso::{b64_key, cookie_pair, csrf_of, send};
use crate::auth::{AuthGuards, MemoryAuthStore, RevokeScope};
use crate::livecell::{FlyAccountPlugin, FlySsoConfig, LivecellPlugin, fly_access_schema_fragment};
use crate::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed_core::SecretString;
use kxed_core::auth::{EntityTypeSchema, SchemaFragment};
use kxed_core::http::Router;
use kxed_core::http::{StatusCode, header};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::fly::Panel;
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSsr};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::NamedTempFile;

struct SpokePage;

impl LiveComponent for SpokePage {
    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "miniapp-workbench"
    }
}

pub(super) async fn boot_seaorm_app(
    slug: &str,
    key_seed: u8,
    db: &NamedTempFile,
    sso: FlySsoConfig,
    shared_store: Option<Arc<MemoryAuthStore>>,
) -> (RunningPluginHarness, Router) {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let mut fly = FlyAccountPlugin::seaorm("/account", "/admin/work", super::seaorm::tables())
        .unwrap()
        .with_schema_fragment(
            SchemaFragment::new(None)
                .with_entity(EntityTypeSchema::new("user").with_member_of(["Role"])),
        )
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(
            r#"
@id("mini.panel.authenticated")
permit(
    principal is user,
    action == Fly::Action::"Panel.Access",
    resource
);
"#,
        )
        .with_sso(sso)
        .with_panels(move |panels| {
            Panel::new("admin", "/admin", panels.accounts())
                .page("work", "Workbench", || SpokePage)
                .register(&runtime)?;
            Ok(())
        });
    let use_cookie_session = shared_store.is_some();
    if let Some(store) = shared_store {
        fly = fly.with_auth_store(store);
    }
    let db_url = format!("sqlite://{}?mode=rwc", db.path().display());
    let app_key = b64_key(key_seed);
    let mut harness = PluginHarness::new()
        .config_override("app.slug", slug)
        .config_override("app.key", app_key.as_str())
        .config_override("database.url", db_url.as_str())
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .config_override("session.cookie.secure", false);
    if use_cookie_session {
        harness = harness.config_override("session.backend", "cookie");
    }
    let running = harness
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(format!("sso.{slug}"))))
        .bundle(fly)
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    (running, router)
}

pub(super) fn form_encoded(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", utf8_percent_encode(v, NON_ALPHANUMERIC)))
        .collect::<Vec<_>>()
        .join("&")
}

#[tokio::test]
async fn stateless_aead_cookie_sso_across_independent_seaorm_databases() {
    let hub_db = NamedTempFile::new().unwrap();
    let mini_db = NamedTempFile::new().unwrap();
    let cookie_key = SecretString::from(b64_key(77));
    let revoked = Arc::new(AtomicBool::new(false));
    let revoked_flag = revoked.clone();

    let hub_sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_cookie_key(cookie_key.clone())
        .with_allowed_redirect_hosts(["miniapp.example.com"]);
    let mini_sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_cookie_key(cookie_key)
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["miniapp.example.com"])
        .with_revocation_check(move |_claims| {
            let flag = revoked_flag.clone();
            async move { flag.load(Ordering::SeqCst) }
        });

    let (mut hub_run, hub) = boot_seaorm_app("hub", 11, &hub_db, hub_sso, None).await;
    let (mut mini_run, mini) = boot_seaorm_app("miniapp", 22, &mini_db, mini_sso, None).await;

    // 仅在 Hub 独立数据库中创建用户，MiniApp 数据库保持空表。
    let hub_accounts = hub_run.state::<crate::livecell::FlyAccounts>().unwrap();
    hub_accounts
        .admin()
        .unwrap()
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice Hub",
            password: PASSWORD,
        })
        .await
        .unwrap();

    let html_mini = [
        (header::ACCEPT, "text/html"),
        (header::HOST, "miniapp.example.com"),
    ];
    let (status, _, loc, _) =
        send(&mini, "GET", "/admin/work", None, &html_mini, String::new()).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(
        loc.as_deref(),
        Some(
            "https://hub.example.com/account/login?next=https%3A%2F%2Fminiapp.example.com%2Fadmin%2Fwork"
        )
    );

    let login_uri = "/account/login?next=https%3A%2F%2Fminiapp.example.com%2Fadmin%2Fwork";
    let (s, cookies, _, html) = send(&hub, "GET", login_uri, None, &[], String::new()).await;
    assert_eq!(s, StatusCode::OK);
    let hub_sess = cookie_pair(&cookies, "hub_session").expect("hub_session");
    let body = form_encoded(&[
        ("csrf", &csrf_of(&html)),
        ("username", "alice"),
        ("password", PASSWORD),
    ]);
    let (s, cookies, loc, body) =
        send(&hub, "POST", "/account/login", Some(&hub_sess), &[], body).await;
    assert_eq!(s, StatusCode::OK);
    assert!(loc.is_none());
    assert!(
        body.contains(
            r#"<meta http-equiv="refresh" content="0;url=https://miniapp.example.com/admin/work">"#
        ),
        "{body}"
    );
    let sso_hdr = cookies
        .iter()
        .find(|c| c.starts_with("kxed_sso="))
        .expect("stateless kxed_sso cookie");
    assert!(
        sso_hdr.to_ascii_lowercase().contains("domain=example.com"),
        "{sso_hdr}"
    );
    let sso_cookie = cookie_pair(&cookies, "kxed_sso").unwrap();

    // 仅携无状态 AEAD Cookie 访问独立数据库的 MiniApp 面板与账户页。
    let (s, _, _, body) = send(
        &mini,
        "GET",
        "/admin/work",
        Some(&sso_cookie),
        &html_mini,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "mini panel body={body}");
    assert!(body.contains("miniapp-workbench"), "{body}");
    assert!(body.contains("Alice Hub"), "ViewerProfile display_name");

    let (s, _, _, body) = send(
        &mini,
        "GET",
        "/account/profile",
        Some(&sso_cookie),
        &html_mini,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "mini profile body={body}");
    assert!(body.contains("Alice Hub"), "{body}");

    // 触发 revocation_check 钩子后，子站立即拒绝放行并跳回总台登录。
    revoked.store(true, Ordering::SeqCst);
    let (s, _, loc, _) = send(
        &mini,
        "GET",
        "/admin/work",
        Some(&sso_cookie),
        &html_mini,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(
        loc.as_deref()
            .is_some_and(|u| u.starts_with("https://hub.example.com/account/login")),
        "{loc:?}"
    );

    // 跨子域登出清除 kxed_sso Cookie（Max-Age=0 + Domain=example.com）；未接 Mesh 时停在提示页，告知 Hub 会话仍在。
    revoked.store(false, Ordering::SeqCst);
    let (s, cookies, _, html) = send(
        &mini,
        "GET",
        "/account/logout",
        Some(&sso_cookie),
        &html_mini,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let mini_sess = cookie_pair(&cookies, "miniapp_session").expect("miniapp_session");
    let combined = format!("{mini_sess}; {sso_cookie}");
    let (s, cookies, _, _) = send(
        &mini,
        "POST",
        "/account/logout",
        Some(&combined),
        &html_mini,
        form_encoded(&[("csrf", &csrf_of(&html))]),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let cleared = cookies
        .iter()
        .find(|c| c.starts_with("kxed_sso=;"))
        .expect("cleared kxed_sso cookie");
    assert!(
        cleared.to_ascii_lowercase().contains("max-age=0"),
        "{cleared}"
    );
    assert!(
        cleared.to_ascii_lowercase().contains("domain=example.com"),
        "{cleared}"
    );

    mini_run.shutdown().await.unwrap();
    hub_run.shutdown().await.unwrap();
}

#[tokio::test]
async fn auth_store_sso_across_independent_seaorm_databases_and_instant_revoke() {
    let hub_db = NamedTempFile::new().unwrap();
    let mini_db = NamedTempFile::new().unwrap();
    let shared_store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let shared_key = SecretString::from(b64_key(88));

    let hub_sso = FlySsoConfig::enabled()
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_shared_key(shared_key.clone())
        .with_allowed_redirect_hosts(["miniapp.example.com"]);
    let mini_sso = FlySsoConfig::enabled()
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_shared_key(shared_key)
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["miniapp.example.com"]);

    let (mut hub_run, hub) =
        boot_seaorm_app("hub", 31, &hub_db, hub_sso, Some(shared_store.clone())).await;
    let (mut mini_run, mini) =
        boot_seaorm_app("miniapp", 32, &mini_db, mini_sso, Some(shared_store)).await;

    let hub_accounts = hub_run.state::<crate::livecell::FlyAccounts>().unwrap();
    let user_id = hub_accounts
        .admin()
        .unwrap()
        .create_user(NewAccount {
            username: "bob",
            display_name: "Bob Hub",
            password: PASSWORD,
        })
        .await
        .unwrap();

    let (s, cookies, _, html) = send(&hub, "GET", "/account/login", None, &[], String::new()).await;
    assert_eq!(s, StatusCode::OK);
    let anon = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso anon");
    let body = form_encoded(&[
        ("csrf", &csrf_of(&html)),
        ("username", "bob"),
        ("password", PASSWORD),
    ]);
    let (s, cookies, _, _) = send(&hub, "POST", "/account/login", Some(&anon), &[], body).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let sso_cookie = cookie_pair(&cookies, "kxed_sso").unwrap();

    let html_mini = [
        (header::ACCEPT, "text/html"),
        (header::HOST, "miniapp.example.com"),
    ];
    let (s, _, _, body) = send(
        &mini,
        "GET",
        "/admin/work",
        Some(&sso_cookie),
        &html_mini,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "mini panel body={body}");
    assert!(body.contains("miniapp-workbench"), "{body}");

    // Hub 撤销会话后，MiniApp 立即踢出（即时全网生效）。
    let guards = hub_run.state::<AuthGuards>().unwrap();
    let auth = guards.get(guards.default_guard().as_str()).unwrap();
    auth.revoke(&user_id.to_string(), RevokeScope::All)
        .await
        .unwrap();
    let (s, _, loc, _) = send(
        &mini,
        "GET",
        "/admin/work",
        Some(&sso_cookie),
        &html_mini,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(
        loc.as_deref()
            .is_some_and(|u| u.starts_with("https://hub.example.com/account/login")),
        "{loc:?}"
    );

    mini_run.shutdown().await.unwrap();
    hub_run.shutdown().await.unwrap();
}
