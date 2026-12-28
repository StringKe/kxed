use crate::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession, TokenScope,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ExposeSecret, GuardName, Identity};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn abilities(values: &[&str]) -> LoginOptions {
    LoginOptions {
        abilities: values.iter().map(|value| value.to_string()).collect(),
        ..LoginOptions::default()
    }
}

/// 令牌的 `abilities` 构成认证层有效范围；完整收窄裁决由 Cedar 引擎内置的 `forbid` 策略执行。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn token_abilities_report_expected_token_scope() {
    let mut running = PluginHarness::new()
        .plugin(AuthPlugin::new().with_store(
            MemoryAuthStore::new(16).unwrap(),
            super::stateful::accepting(),
        ))
        .boot()
        .await
        .expect("boot AuthPlugin");
    let guards = running.require_state::<AuthGuards>().unwrap();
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
    assert_eq!(
        guards.token_scope(&limited).await.unwrap(),
        TokenScope::Abilities(vec![
            "report.view".to_string(),
            "docs.read".to_string(),
            "billing.view".to_string()
        ])
    );
    let queued = Identity::clone(&limited.for_task());
    assert_eq!(queued.auth_session(), None);
    assert!(matches!(
        guards.token_scope(&queued).await.unwrap(),
        TokenScope::Abilities(_)
    ));

    for options in [LoginOptions::default(), abilities(&["*"])] {
        let full = sessions
            .issue_token(AuthPrincipal::new("7"), options)
            .await
            .unwrap();
        let full = identity_of(full.token.expose_secret()).await;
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

    let jwt = Identity::new(GuardName::new("user").unwrap(), "7", "jwt").unwrap();
    assert_eq!(guards.token_scope(&jwt).await.unwrap(), TokenScope::Account);

    let forged = Identity::new(GuardName::new("user").unwrap(), "7", "token")
        .unwrap()
        .with_auth_session("_00000000000000000000000000000000")
        .unwrap();
    assert_eq!(
        guards.token_scope(&forged).await.unwrap(),
        TokenScope::Revoked
    );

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
