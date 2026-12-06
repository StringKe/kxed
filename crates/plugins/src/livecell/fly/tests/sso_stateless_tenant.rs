//! 无状态 AEAD Cookie SSO 租户与角色声明回归测试：覆盖 `login`、`challenge`（含 `sso_next`）、切换租户、改密，以及 Spoke 验签与 `allows_mesh_iam_spoke`。

use super::seaorm::{Migrator, PASSWORD, TOTP_KEY};
use super::sso::{b64_key, cookie_pair, csrf_of, send};
use crate::auth::{TotpSecret, TOTP_STEP_SECONDS};
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::seaorm::{MigrationLock, SeaOrmPlugin};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{GuardName, SecretString};
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::fly::Panel;
use kxed_livecell::{Html, LiveComponent, RenderCtx};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::time::{Duration, UNIX_EPOCH};
use tempfile::NamedTempFile;

struct SpokeWork;

impl LiveComponent for SpokeWork {
    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("spoke-work-ok")
    }
}

fn form_encoded(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", utf8_percent_encode(v, NON_ALPHANUMERIC)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn verify_cookie(sso: &FlySsoConfig, cookie: &str) -> StatelessSsoClaims {
    let rt = StatelessSsoRuntime::from_config(
        sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_str(cookie).unwrap());
    rt.verify_headers(&headers)
        .await
        .expect("valid stateless cookie")
}

fn sso_pair(key_seed: u8) -> (FlySsoConfig, FlySsoConfig) {
    let cookie_key = SecretString::from(b64_key(key_seed));
    let hub = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_cookie_key(cookie_key.clone())
        .with_allowed_redirect_hosts(["spoke.example.com"]);
    let spoke = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_cookie_key(cookie_key)
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["spoke.example.com"]);
    (hub, spoke)
}

async fn post_login(
    router: &Router,
    login_uri: &str,
    username: &str,
    password: &str,
) -> (StatusCode, String, Option<String>, Vec<String>) {
    let (s, cookies, _, html) = send(router, "GET", login_uri, None, &[], String::new()).await;
    assert_eq!(s, StatusCode::OK);
    let sess = cookie_pair(&cookies, "hub_session").unwrap();
    let body = form_encoded(&[
        ("csrf", &csrf_of(&html)),
        ("username", username),
        ("password", password),
    ]);
    let (s, cookies, loc, _) = send(router, "POST", "/account/login", Some(&sess), &[], body).await;
    let next_sess = cookie_pair(&cookies, "hub_session").unwrap_or(sess);
    (s, next_sess, loc, cookies)
}

async fn boot_app(
    slug: &str,
    key_seed: u8,
    db: &NamedTempFile,
    sso: FlySsoConfig,
) -> (RunningPluginHarness, Router) {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let fly = FlyAccountPlugin::seaorm("/account", "/admin/work")
        .unwrap()
        .with_tenancy(crate::livecell::Tenancy::Multi)
        .with_sso(sso)
        .with_panels(move |panels| {
            Panel::new("admin", "/admin", panels.accounts())
                .page("work", "Workbench", || SpokeWork)
                .register(&runtime)?;
            Ok(())
        });
    let db_url = format!("sqlite://{}?mode=rwc", db.path().display());
    let app_key = b64_key(key_seed);
    let running = PluginHarness::new()
        .config_override("app.slug", slug)
        .config_override("app.key", app_key.as_str())
        .config_override("database.url", db_url.as_str())
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .config_override("session.cookie.secure", false)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(format!("sso.{slug}"))))
        .plugin(fly)
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    (running, router)
}

#[tokio::test]
async fn stateless_sso_login_challenge_tenant_switch_and_password_change_issue_tenant_and_roles() {
    let hub_db = NamedTempFile::new().unwrap();
    let spoke_db = NamedTempFile::new().unwrap();
    let (hub_sso, spoke_sso) = sso_pair(91);
    let (mut hub_run, hub) = boot_app("hub", 15, &hub_db, hub_sso).await;
    let (mut spoke_run, spoke) = boot_app("spoke", 25, &spoke_db, spoke_sso.clone()).await;

    let hub_accounts = hub_run.state::<FlyAccounts>().unwrap();
    let admin = hub_accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    admin.create_tenant("beta", "Beta").await.unwrap();

    // 1. 单租户用户：login + sso_next 签出带 tenant 与 roles 的无状态 Cookie。
    let alice = admin
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "owner")
        .await
        .unwrap();

    let next_uri = "/account/login?next=https%3A%2F%2Fspoke.example.com%2Fadmin%2Fwork";
    let (s, _, loc, cookies) = post_login(&hub, next_uri, "alice", PASSWORD).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(loc.as_deref(), Some("https://spoke.example.com/admin/work"));
    let sso_cookie = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso after login");
    let claims = verify_cookie(&spoke_sso, &sso_cookie).await;
    assert_eq!(claims.tenant.as_deref(), Some("acme"));
    assert_eq!(claims.roles, vec!["owner"]);

    let html_spoke = [
        (header::ACCEPT, "text/html"),
        (header::HOST, "spoke.example.com"),
    ];
    let (s, _, _, body) = send(
        &spoke,
        "GET",
        "/admin/work",
        Some(&sso_cookie),
        &html_spoke,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "spoke body={body}");
    assert!(body.contains("spoke-work-ok"));

    // 2. 单租户 + TOTP 用户：challenge + sso_next 保留回跳并签出带 tenant 与 roles 的 Cookie。
    let bob = admin
        .create_user(NewAccount {
            username: "bob",
            display_name: "Bob",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin
        .add_member_in_tenant(bob, "acme", "editor")
        .await
        .unwrap();
    let secret = TotpSecret::from_bytes(b"kxed-sso-totp-secret").unwrap();
    admin.import_totp(bob, secret.as_bytes()).await.unwrap();

    let (s, chall_sess, loc, _) = post_login(&hub, next_uri, "bob", PASSWORD).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(loc.as_deref(), Some("/account/challenge"));

    let (s, cookies, _, html) = send(
        &hub,
        "GET",
        "/account/challenge",
        Some(&chall_sess),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let chall_sess = cookie_pair(&cookies, "hub_session").unwrap_or(chall_sess);
    let now = kxed_core::clock::now().duration_since(UNIX_EPOCH).unwrap();
    let code = secret.code(now.as_secs() as i64 / TOTP_STEP_SECONDS);
    let body = form_encoded(&[("csrf", &csrf_of(&html)), ("code", &code)]);
    let (s, cookies, loc, _) = send(
        &hub,
        "POST",
        "/account/challenge",
        Some(&chall_sess),
        &[],
        body,
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(loc.as_deref(), Some("https://spoke.example.com/admin/work"));
    let chall_cookie = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso after challenge");
    let claims = verify_cookie(&spoke_sso, &chall_cookie).await;
    assert_eq!(claims.tenant.as_deref(), Some("acme"));
    assert_eq!(claims.roles, vec!["editor"]);

    // 3. 多租户用户切换租户：重签带新 tenant 与新 roles 的 Cookie。
    let carol = admin
        .create_user(NewAccount {
            username: "carol",
            display_name: "Carol",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin
        .add_member_in_tenant(carol, "acme", "viewer")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(carol, "beta", "admin")
        .await
        .unwrap();

    let (s, sess, _, _) = post_login(&hub, "/account/login", "carol", PASSWORD).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let (s, cookies, _, html) = send(
        &hub,
        "GET",
        "/account/tenant?tenant=beta",
        Some(&sess),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let sess = cookie_pair(&cookies, "hub_session").unwrap_or(sess);
    let body = form_encoded(&[("csrf", &csrf_of(&html)), ("tenant", "beta")]);
    let (s, cookies, _, _) = send(&hub, "POST", "/account/tenant", Some(&sess), &[], body).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let switched = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso after tenant switch");
    let claims = verify_cookie(&spoke_sso, &switched).await;
    assert_eq!(claims.tenant.as_deref(), Some("beta"));
    assert_eq!(claims.roles, vec!["admin"]);

    // 4. 改密：清除旧无状态 Cookie，新密码重登后重新签出带 tenant 与 roles 的新 Cookie。
    let (s, alice_sess, _, cookies) = post_login(&hub, "/account/login", "alice", PASSWORD).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let alice_sso = cookie_pair(&cookies, "kxed_sso").expect("alice kxed_sso");
    assert_eq!(
        verify_cookie(&spoke_sso, &alice_sso)
            .await
            .tenant
            .as_deref(),
        Some("acme")
    );

    let (s, cookies, _, html) = send(
        &hub,
        "GET",
        "/account/profile",
        Some(&alice_sess),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let alice_sess = cookie_pair(&cookies, "hub_session").unwrap_or(alice_sess);
    let new_password = "new-strong-password-42";
    let body = form_encoded(&[
        ("csrf", &csrf_of(&html)),
        ("current_password", PASSWORD),
        ("password", new_password),
        ("password_confirmation", new_password),
    ]);
    let (s, cookies, _, _) = send(
        &hub,
        "POST",
        "/account/password",
        Some(&alice_sess),
        &[],
        body,
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let cleared = cookies
        .iter()
        .find(|c| c.starts_with("kxed_sso=;"))
        .expect("password change must clear old stateless kxed_sso cookie");
    assert!(
        cleared.to_ascii_lowercase().contains("max-age=0"),
        "{cleared}"
    );

    let (s, _, _, cookies) = post_login(&hub, next_uri, "alice", new_password).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let reissued = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso after password relogin");
    let claims = verify_cookie(&spoke_sso, &reissued).await;
    assert_eq!(claims.tenant.as_deref(), Some("acme"));
    assert_eq!(claims.roles, vec!["owner"]);

    spoke_run.shutdown().await.unwrap();
    hub_run.shutdown().await.unwrap();
}

#[cfg(feature = "mesh-iam")]
#[tokio::test]
async fn stateless_sso_cookie_passes_mesh_iam_spoke_authorization() {
    use crate::mesh::iam::{
        AppManifest, IamRole, IamStore, MemoryIamStore, MeshIamHub, MeshIamSpoke,
    };
    use crate::mesh::{MeshConfig, MeshPlugin};

    let hub_db = NamedTempFile::new().unwrap();
    let spoke_db = NamedTempFile::new().unwrap();
    let (hub_sso, spoke_sso) = sso_pair(92);

    let (mut hub_run, hub_router) = boot_app("hub", 31, &hub_db, hub_sso).await;
    let hub_accounts = hub_run.state::<FlyAccounts>().unwrap();
    let admin = hub_accounts.admin().unwrap();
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
        .add_member_in_tenant(alice, "acme", "owner")
        .await
        .unwrap();

    let iam_store = std::sync::Arc::new(MemoryIamStore::new());
    let spoke_manifest =
        AppManifest::new("spoke", "Spoke App", "https://spoke.example.com/admin/work")
            .with_roles(["editor"]);
    iam_store
        .register_app(spoke_manifest.clone())
        .await
        .unwrap();
    let role = iam_store
        .upsert_role(IamRole::new("editor", "Editor").with_permission("spoke:*"))
        .await
        .unwrap();
    iam_store
        .assign_role(&alice.to_string(), "acme", &role.id)
        .await
        .unwrap();
    let resolved = MeshIamHub::new(iam_store)
        .resolve_local_in_tenant(&alice.to_string(), "acme", "spoke")
        .await
        .unwrap();

    let iam_spoke = MeshIamSpoke::new("hub", spoke_manifest);
    iam_spoke
        .seed_cache_for_test(&alice.to_string(), "acme", resolved)
        .await;

    let spoke_livecell = LivecellPlugin::new();
    let spoke_rt = spoke_livecell.runtime();
    let spoke_fly = FlyAccountPlugin::seaorm("/account", "/admin/work")
        .unwrap()
        .with_sso(spoke_sso.clone())
        .with_panels(move |panels| {
            Panel::new("admin", "/admin", panels.accounts())
                .page("work", "Workbench", || SpokeWork)
                .register(&spoke_rt)?;
            Ok(())
        });
    let spoke_db_url = format!("sqlite://{}?mode=rwc", spoke_db.path().display());
    let spoke_app_key = b64_key(32);
    let spoke_mesh_cfg = MeshConfig {
        enabled: true,
        psk: Some(SecretString::from(b64_key(93))),
        require_tls: false,
        ..MeshConfig::default()
    };
    let mut spoke_run = PluginHarness::new()
        .config_override("app.slug", "spoke")
        .config_override("app.key", spoke_app_key.as_str())
        .config_override("database.url", spoke_db_url.as_str())
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .config_override("session.cookie.secure", false)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("sso.iam.spoke")))
        .plugin(
            MeshPlugin::new()
                .with_config(spoke_mesh_cfg)
                .with_iam_spoke(iam_spoke),
        )
        .plugin(spoke_fly)
        .plugin(spoke_livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let spoke_router = spoke_run.http().unwrap();

    // 通过 Hub login + sso_next 签出带 tenant 与 roles 的无状态 Cookie，访问挂载 MeshIamSpoke 的 Spoke 面板应放行 200。
    let next_uri = "/account/login?next=https%3A%2F%2Fspoke.example.com%2Fadmin%2Fwork";
    let (s, _, _, cookies) = post_login(&hub_router, next_uri, "alice", PASSWORD).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let sso_cookie = cookie_pair(&cookies, "kxed_sso").unwrap();

    let html_spoke = [
        (header::ACCEPT, "text/html"),
        (header::HOST, "spoke.example.com"),
    ];
    let (s, _, _, body) = send(
        &spoke_router,
        "GET",
        "/admin/work",
        Some(&sso_cookie),
        &html_spoke,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "mesh iam spoke must allow 200: {body}");
    assert!(body.contains("spoke-work-ok"));

    // 反例：若无状态 Cookie 缺少 tenant（旧 Bug 症状），MeshIamSpoke 必须拒绝返回 403。
    let rt = StatelessSsoRuntime::from_config(
        &spoke_sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let now = kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let tenantless_claims = StatelessSsoClaims::new(alice.to_string(), now, now + 3600);
    let tenantless_hdr = rt
        .set_cookie_header(&tenantless_claims)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let tenantless_cookie = tenantless_hdr.split(';').next().unwrap();
    let (s, _, _, _) = send(
        &spoke_router,
        "GET",
        "/admin/work",
        Some(tenantless_cookie),
        &html_spoke,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    spoke_run.shutdown().await.unwrap();
    hub_run.shutdown().await.unwrap();
}
