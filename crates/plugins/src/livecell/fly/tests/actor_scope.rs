//! token 的 abilities 是账户权限的上限：abilities 不含 `*` 的 token 不带租户角色，`actor_of` 是 403 `fly_account_denied`，`member_role_of` 为 `None`，代登录者写入因此什么都不写；缺省 abilities 的 token 与没有认证记录的身份照常取得调用者。

use super::commands::{booted_with, scratch, PASSWORD};
use crate::auth::{AuthPrincipal, AuthSessions, LoginOptions, LoginStep, RevokeScope};
use crate::livecell::{AppCtxLivecell, FlyAccounts};
use kxed_core::{ExposeSecret, SecretString, StatusCode};
use kxed_livecell::fly::account::{NewAccount, TenantRole, TenantRoles};
use kxed_livecell::Viewer;

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

async fn token_viewer(
    sessions: &AuthSessions,
    principal: AuthPrincipal,
    abilities: &[&str],
) -> Viewer {
    let options = LoginOptions {
        abilities: abilities
            .iter()
            .map(|ability| ability.to_string())
            .collect(),
        ..LoginOptions::default()
    };
    let issued = sessions.issue_token(principal, options).await.unwrap();
    let token = issued.token.expose_secret();
    let identity = sessions.authenticate_token(token).await.unwrap();
    crate::livecell::assembly::viewer(Some(&identity))
}

#[tokio::test]
async fn a_narrowed_token_is_no_actor_and_holds_no_tenant_role() {
    let directory = scratch();
    let mut running = booted_with(&directory, |plugin| plugin.with_roles::<Roles>()).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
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
    let ctx = running.app().clone();
    let two_factor = ctx.fly_two_factor().unwrap();
    let login = two_factor.login("alice", SecretString::from(PASSWORD), Some("acme"));
    let Ok(LoginStep::Authenticated(alice)) = login.await else {
        panic!("alice signs in with the password alone");
    };
    let sessions = two_factor.auth_sessions();

    let narrowed = token_viewer(&sessions, alice.clone(), &["orders:read"]).await;
    let refused = accounts.actor_of(&narrowed).await.unwrap_err();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), Some("fly_account_denied"));
    assert!(refused.to_string().contains("abilities"), "{refused}");
    assert_eq!(accounts.member_role_of(&narrowed).await.unwrap(), None);

    let full = token_viewer(&sessions, alice.clone(), &["*"]).await;
    assert_eq!(
        accounts.member_role_of(&full).await.unwrap().as_deref(),
        Some("admin")
    );
    let actor = accounts.actor_of(&full).await.unwrap();
    assert_eq!(actor.id(), ids[0]);
    let as_alice = accounts.admin_for(actor).unwrap();
    assert!(as_alice
        .add_member_in_tenant(ids[1], "acme", "member")
        .await
        .unwrap());

    // 认证记录已撤销的 viewer 是 401，不按没有记录的身份放行。
    let revoked = token_viewer(&sessions, alice.clone(), &["*"]).await;
    sessions
        .revoke(&alice.subject, RevokeScope::All)
        .await
        .unwrap();
    let signed_out = accounts.actor_of(&revoked).await.unwrap_err();
    assert_eq!(signed_out.status(), StatusCode::UNAUTHORIZED);

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
