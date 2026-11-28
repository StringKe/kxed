use crate::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession, TokenScope,
};
use kxed_core::access::{AccessError, Grants, GuardAccess, GuardAccessRegistry};
use kxed_core::testing::PluginHarness;
use kxed_core::{ExposeSecret, GuardName, Identity};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct StaffAccess;

impl GuardAccess for StaffAccess {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::new(
            ["staff"],
            ["report.view", "report.edit", "docs.*"],
        )?)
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

/// 令牌的 `abilities` 构成账户权限上限：注册到 `GuardAccessRegistry` 的权限源按其求交集收窄，`AppCtx::require_role` 与 `require_permission` 同步受限。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn token_abilities_cap_the_registered_grants() {
    let mut running = PluginHarness::new()
        .plugin(
            AuthPlugin::new()
                .with_store(
                    MemoryAuthStore::new(16).unwrap(),
                    super::stateful::accepting(),
                )
                .with_access(StaffAccess),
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
    // 进入 Task 后没有认证会话，上限随身份的 abilities 快照一起走。
    let queued = Identity::clone(&limited.for_task());
    assert_eq!(queued.auth_session(), None);
    let grants = registry.grants(&queued).await.unwrap();
    assert_eq!(permissions(&grants), ["docs.read", "report.view"]);
    assert!(matches!(
        guards.token_scope(&queued).await.unwrap(),
        TokenScope::Abilities(_)
    ));

    // 缺省 LoginOptions 与显式 `*` 一样带账户的全部角色与权限。
    for options in [LoginOptions::default(), abilities(&["*"])] {
        let full = sessions
            .issue_token(AuthPrincipal::new("7"), options)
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
    }
    let full = sessions
        .issue_token(AuthPrincipal::new("7"), LoginOptions::default())
        .await
        .unwrap();
    let full = identity_of(full.token.expose_secret()).await;

    let empty = sessions
        .issue_token(AuthPrincipal::new("7"), abilities(&[]))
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

struct Switch(Arc<AtomicBool>);

impl AuthSessionValidator for Switch {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(self.0.load(Ordering::SeqCst))
    }
}

/// 公开的 `token_scope` 不依赖调用方先复查身份：账户被 validator 判为失效、记录尚未撤销时同样给出 `Revoked`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn token_scope_rejects_an_account_the_validator_disabled() {
    let enabled = Arc::new(AtomicBool::new(true));
    let mut running = PluginHarness::new()
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), Switch(enabled.clone())),
        )
        .boot()
        .await
        .expect("boot AuthPlugin");
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").unwrap().clone();
    let issued = sessions
        .issue_token(AuthPrincipal::new("7"), abilities(&["report.view"]))
        .await
        .unwrap();
    let identity = sessions
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(
        guards.token_scope(&identity).await.unwrap(),
        TokenScope::Abilities(vec!["report.view".to_string()])
    );
    enabled.store(false, Ordering::SeqCst);
    assert_eq!(
        guards.token_scope(&identity).await.unwrap(),
        TokenScope::Revoked
    );
    running.shutdown().await.unwrap();
}
