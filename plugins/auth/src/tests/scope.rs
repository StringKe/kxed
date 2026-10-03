use crate::{AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions, MemoryAuthStore, TokenScope};
use kxed_core::access::{AccessFuture, Grants, GuardAccess, GuardAccessRegistry};
use kxed_core::testing::PluginHarness;
use kxed_core::{ExposeSecret, GuardName, Identity};
use std::sync::Arc;

struct StaffAccess;

impl GuardAccess for StaffAccess {
    fn grants<'a>(&'a self, _: &'a Identity) -> AccessFuture<'a> {
        Box::pin(async {
            Ok(Grants::new(["staff"], ["report.view", "report.edit", "docs.*"]).unwrap())
        })
    }
}

fn abilities(values: &[&str]) -> LoginOptions {
    LoginOptions {
        abilities: values.iter().map(|value| value.to_string()).collect(),
        ..LoginOptions::default()
    }
}

fn permissions(grants: &Grants) -> Vec<&str> {
    grants.permissions().collect()
}

/// token 的 abilities 是账户权限的上限：注册到 GuardAccessRegistry 的来源按它收窄，
/// `AppCtx::require_role` 与 `require_permission` 因此同样受限。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn token_abilities_cap_the_registered_grants() {
    let mut running = PluginHarness::new()
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(16).unwrap()),
                    super::stateful::accepting(),
                )
                .with_access(Arc::new(StaffAccess)),
        )
        .boot()
        .await
        .expect("boot AuthPlugin");
    let guards = running.require_state::<AuthGuards>().unwrap();
    let registry = running.require_state::<GuardAccessRegistry>().unwrap();
    let sessions = guards.get("user").unwrap().clone();
    let identity_of = |token: &str| {
        let sessions = sessions.clone();
        let token = token.to_string();
        async move { sessions.authenticate_token(&token).await.unwrap() }
    };

    let limited = sessions
        .issue_token(
            AuthPrincipal::new("7"),
            abilities(&["report.view", "docs.read", "billing.view"]),
        )
        .await
        .unwrap();
    let limited = identity_of(limited.token.expose_secret()).await;
    let grants = registry.grants(&limited).await.unwrap();
    assert_eq!(grants.roles().count(), 0);
    assert_eq!(permissions(&grants), ["docs.read", "report.view"]);
    assert_eq!(
        guards.token_scope(&limited).await.unwrap(),
        TokenScope::Abilities(vec![
            "report.view".to_string(),
            "docs.read".to_string(),
            "billing.view".to_string()
        ])
    );

    let full = sessions
        .issue_token(AuthPrincipal::new("7"), abilities(&["*"]))
        .await
        .unwrap();
    let full = identity_of(full.token.expose_secret()).await;
    let grants = registry.grants(&full).await.unwrap();
    assert!(grants.has_role("staff"));
    assert_eq!(permissions(&grants).len(), 3);
    assert_eq!(
        guards.token_scope(&full).await.unwrap(),
        TokenScope::Account
    );

    let empty = sessions
        .issue_token(AuthPrincipal::new("7"), LoginOptions::default())
        .await
        .unwrap();
    let empty = identity_of(empty.token.expose_secret()).await;
    assert_eq!(registry.grants(&empty).await.unwrap(), Grants::default());

    let jwt = Identity::new(GuardName::new("user").unwrap(), "7", "jwt").unwrap();
    assert_eq!(guards.token_scope(&jwt).await.unwrap(), TokenScope::Account);
    assert!(registry.grants(&jwt).await.unwrap().has_role("staff"));

    let forged = Identity::new(GuardName::new("user").unwrap(), "7", "token")
        .unwrap()
        .with_auth_session("_00000000000000000000000000000000")
        .unwrap();
    assert_eq!(
        guards.token_scope(&forged).await.unwrap(),
        TokenScope::Revoked
    );
    assert_eq!(registry.grants(&forged).await.unwrap(), Grants::default());

    let impostor = Identity::new(GuardName::new("user").unwrap(), "8", "token")
        .unwrap()
        .with_auth_session(full.auth_session().unwrap())
        .unwrap();
    assert_eq!(
        guards.token_scope(&impostor).await.unwrap(),
        TokenScope::Revoked
    );
    running.shutdown().await.unwrap();
}
