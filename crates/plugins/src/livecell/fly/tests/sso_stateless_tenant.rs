//! 无状态 AEAD Cookie SSO 租户与角色声明回归测试：覆盖 `login`、`challenge`（含 `sso_next`）、切换租户、改密，以及 Spoke 验签与 `allows_mesh_iam_spoke`。

use super::seaorm::{Migrator, PASSWORD, TOTP_KEY};
use super::sso::{b64_key, cookie_pair, csrf_of, send};
use crate::auth::{TotpSecret, TOTP_STEP_SECONDS};
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime};
use crate::livecell::{
    fly_access_schema_fragment, FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin,
};
use crate::seaorm::{MigrationLock, SeaOrmPlugin};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::Router;
use kxed_core::auth::{EntityTypeSchema, SchemaFragment};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{GuardName, SecretString};
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::fly::Panel;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSink};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::time::{Duration, UNIX_EPOCH};
use tempfile::NamedTempFile;

struct SpokeWork;

impl LiveComponent for SpokeWork {
    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("spoke-work-ok");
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
) -> (StatusCode, String, Option<String>, Vec<String>, String) {
    let (s, cookies, _, html) = send(router, "GET", login_uri, None, &[], String::new()).await;
    assert_eq!(s, StatusCode::OK);
    let sess = cookie_pair(&cookies, "hub_session").unwrap();
    let body = form_encoded(&[
        ("csrf", &csrf_of(&html)),
        ("username", username),
        ("password", password),
    ]);
    let (s, cookies, loc, resp_body) =
        send(router, "POST", "/account/login", Some(&sess), &[], body).await;
    let next_sess = cookie_pair(&cookies, "hub_session").unwrap_or(sess);
    (s, next_sess, loc, cookies, resp_body)
}

async fn boot_app(
    slug: &str,
    key_seed: u8,
    db: &NamedTempFile,
    sso: FlySsoConfig,
) -> (RunningPluginHarness, Router) {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let fly = FlyAccountPlugin::seaorm("/account", "/admin/work", super::seaorm::tables())
        .unwrap()
        .with_schema_fragment(
            SchemaFragment::new(None)
                .with_entity(EntityTypeSchema::new("user").with_member_of(["Role"])),
        )
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(
            r#"
@id("spoke.panel.owner")
permit(
    principal in Role::"owner",
    action == Fly::Action::"Panel.Access",
    resource
);
"#,
        )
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
    let (s, _, loc, cookies, body) = post_login(&hub, next_uri, "alice", PASSWORD).await;
    assert_eq!(s, StatusCode::OK);
    assert!(loc.is_none());
    assert!(
        body.contains(
            r#"<meta http-equiv="refresh" content="0;url=https://spoke.example.com/admin/work">"#
        ),
        "{body}"
    );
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

    let (s, chall_sess, loc, _, _) = post_login(&hub, next_uri, "bob", PASSWORD).await;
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
    let (s, cookies, loc, resp_body) = send(
        &hub,
        "POST",
        "/account/challenge",
        Some(&chall_sess),
        &[],
        body,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(loc.is_none());
    assert!(
        resp_body.contains(
            r#"<meta http-equiv="refresh" content="0;url=https://spoke.example.com/admin/work">"#
        ),
        "{resp_body}"
    );
    let chall_cookie = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso after challenge");
    let claims = verify_cookie(&spoke_sso, &chall_cookie).await;
    assert_eq!(claims.tenant.as_deref(), Some("acme"));
    assert_eq!(claims.roles, vec!["editor"]);

    // Bob 角色是 editor，不在 Spoke 的 owner 放行策略内：fail-closed 拒绝（403）。
    let (s, _, _, _) = send(
        &spoke,
        "GET",
        "/admin/work",
        Some(&chall_cookie),
        &html_spoke,
        String::new(),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "editor must be denied by spoke Cedar policy"
    );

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

    let (s, sess, _, _, _) = post_login(&hub, "/account/login", "carol", PASSWORD).await;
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
    let (s, alice_sess, _, cookies, _) =
        post_login(&hub, "/account/login", "alice", PASSWORD).await;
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

    let (s, _, loc, cookies, body) = post_login(&hub, next_uri, "alice", new_password).await;
    assert_eq!(s, StatusCode::OK);
    assert!(loc.is_none());
    assert!(
        body.contains(
            r#"<meta http-equiv="refresh" content="0;url=https://spoke.example.com/admin/work">"#
        ),
        "{body}"
    );
    let reissued = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso after password relogin");
    let claims = verify_cookie(&spoke_sso, &reissued).await;
    assert_eq!(claims.tenant.as_deref(), Some("acme"));
    assert_eq!(claims.roles, vec!["owner"]);

    spoke_run.shutdown().await.unwrap();
    hub_run.shutdown().await.unwrap();
}
