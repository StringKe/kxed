//! `admin_of(&viewer)` 一步取得代登录者写入的管理面，与 `admin_for(actor_of(&viewer).await?)` 同一结论：匿名 401，abilities 收窄的 token 403 `fly_account_denied`，浏览器会话登录的管理员照常写入。

use super::seaorm::{database, plugin, PASSWORD, TOTP_KEY};
use super::support::Browser;
use crate::auth::{LoginOptions, LoginStep};
use crate::livecell::{AppCtxLivecell, FlyAccounts};
use axum::extract::Path;
use axum::routing::get;
use axum::Router;
use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString, StatusCode};
use kxed_livecell::fly::account::{NewAccount, TenantRole, TenantRoles};
use kxed_livecell::Viewer;

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

/// 代登录者把 `user` 加进 acme；调用者取自这次请求的认证身份，不收请求里的调用者 id。
async fn invite(ctx: AppCtx, Path(user): Path<i64>) -> Result<StatusCode, AppErr> {
    let identity = ctx.identity();
    let viewer = crate::livecell::assembly::viewer(identity.as_deref());
    let accounts = ctx.fly_accounts()?;
    let admin = accounts.admin_of(&viewer).await?;
    admin.add_member_in_tenant(user, "acme", "member").await?;
    Ok(StatusCode::NO_CONTENT)
}

#[tokio::test]
async fn admin_of_refuses_anonymous_and_narrowed_tokens_and_serves_a_session() {
    let app_key =
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
            .to_owned();
    let mut running = database()
        .config_override("app.key", app_key.as_str())
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(plugin().with_roles::<Roles>())
        .boot_http(Router::new().route("/invite/{user}", get(invite)), None)
        .await
        .unwrap();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let mut ids = Vec::new();
    for username in ["alice", "carol"] {
        let account = NewAccount {
            username,
            display_name: username,
            password: PASSWORD,
        };
        ids.push(admin.create_user(account).await.unwrap());
    }
    admin
        .add_member_in_tenant(ids[0], "acme", "admin")
        .await
        .unwrap();

    let anonymous = accounts.admin_of(&Viewer::anonymous()).await.err();
    let anonymous = anonymous.expect("an anonymous viewer has no actor");
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    let two_factor = running.app().fly_two_factor().unwrap();
    let login = two_factor.login("alice", SecretString::from(PASSWORD), Some("acme"));
    let Ok(LoginStep::Authenticated(alice)) = login.await else {
        panic!("alice signs in with the password alone");
    };
    let options = LoginOptions {
        abilities: vec!["orders:read".to_owned()],
        ..LoginOptions::default()
    };
    let sessions = two_factor.auth_sessions();
    let issued = sessions.issue_token(alice, options).await.unwrap();
    let identity = sessions
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    let narrowed = crate::livecell::assembly::viewer(Some(&identity));
    let refused = accounts.admin_of(&narrowed).await.err();
    let refused = refused.expect("a narrowed token has no actor");
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), Some("fly_account_denied"));

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let page = browser.get("/account/login").await;
    let credentials = [("username", "alice"), ("password", PASSWORD)];
    let signed_in = browser
        .post("/account/login", &page.csrf(), &credentials)
        .await;
    assert!(signed_in.location.is_some(), "{}", signed_in.html);
    let invited = browser.get(&format!("/invite/{}", ids[1])).await;
    assert_eq!(invited.status, StatusCode::NO_CONTENT, "{}", invited.html);
    let role = admin.find_role_in_tenant(ids[1], "acme").await.unwrap();
    assert_eq!(role.as_deref(), Some("member"));
    running.shutdown().await.unwrap();
}
