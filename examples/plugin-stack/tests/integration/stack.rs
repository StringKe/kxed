use crate::support;
use kxed::app::Running;
use kxed::auth::{AuthContext, Authorizer, AuthzError, AuthzRequest, PrincipalUid};
use kxed::config::{ConfigError, SecretString};
use kxed::identity::{GuardName, Identity};
use kxed::plugin::Plugin;
use kxed::prelude::*;
use kxed_plugins::auth::argon2::{Argon2, PasswordHasher as _};
use kxed_plugins::auth::{AuthPlugin, PasswordVerifier};
use kxed_plugins::cache::{Cache, CachePlugin, CacheValue};
use kxed_plugins::redis::{RedisConfig, RedisPlugin, RedisPool};
use kxed_plugins::seaorm::{DatabaseConfig, DatabaseConnection, SeaOrmPlugin};
use kxed_plugins::security::SecurityPlugin;
use kxed_plugins::session::{
    SessionConfig, SessionPlugin, SessionStoreLocality, SessionStoreScope,
};
use std::any::type_name;
use std::sync::Arc;

#[test]
fn configured_stack_boots_and_serves_plugin_state() {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(stack_behavior());
}

async fn stack_behavior() {
    let running = kxed_example_plugin_stack::build_app(support::ephemeral("test"))
        .start()
        .await
        .unwrap();

    assert_eq!(
        running
            .config::<kxed_example_plugin_stack::StackConfig>()
            .unwrap()
            .name,
        "kxed plugin stack test"
    );
    assert_ready::<SecurityPlugin>(&running);
    assert_ready::<SessionPlugin>(&running);
    assert_ready::<AuthPlugin>(&running);
    assert_ready::<CachePlugin>(&running);
    assert_ready::<SeaOrmPlugin>(&running);
    assert_ready::<RedisPlugin>(&running);
    assert!(running.state::<RedisPool>().is_none());
    let session_store = running.state::<SessionStoreScope>().unwrap();
    assert_eq!(session_store.locality(), SessionStoreLocality::ProcessLocal);
    assert!(!session_store.is_degraded());

    let cache = running.state::<Cache>().unwrap();
    let key = "account:alice";
    let value: CacheValue = Arc::from(&b"cached-profile"[..]);
    cache.insert(key, value.clone()).await.unwrap();
    assert!(Arc::ptr_eq(&cache.get(key).await.unwrap().unwrap(), &value));

    running
        .state::<DatabaseConnection>()
        .unwrap()
        .ping()
        .await
        .unwrap();
    let identity = Identity::new(GuardName::new("user").unwrap(), "1001", "test")
        .unwrap()
        .with_tenant("example")
        .unwrap();
    let authorizer = running.state::<Arc<dyn Authorizer>>().unwrap();
    let request = AuthzRequest::new(
        PrincipalUid::new("System", "1001").unwrap(),
        "Auth::ChangePassword",
    )
    .with_context(AuthContext::from_identity(&identity));
    assert!(matches!(
        authorizer.authorize(&request).await,
        Err(AuthzError::Forbidden { .. })
    ));

    let hash = Argon2::default()
        .hash_password(b"correct horse")
        .unwrap()
        .to_string();
    let password = running.state::<PasswordVerifier>().unwrap();
    assert!(
        password
            .verify(SecretString::from("correct horse"), hash)
            .await
            .unwrap()
    );

    running.shutdown().await.unwrap();
    assert!(cache.get(key).await.unwrap().is_none());
}

#[test]
fn external_config_fails_closed_without_secrets() {
    let repository = support::repository("external");
    let app = repository
        .config::<kxed_example_plugin_stack::StackConfig>()
        .unwrap();
    assert!(!app.demo_token_issuer);
    assert!(
        repository
            .config::<kxed_plugins::auth::AuthConfig>()
            .is_err()
    );
    assert!(repository.config::<DatabaseConfig>().is_err());
    assert!(!repository.config::<RedisConfig>().unwrap().is_configured());
    assert!(repository.config::<SessionConfig>().is_err());
}

#[test]
fn custom_environments_require_injected_secrets() {
    let repository = support::repository("staging");
    assert!(
        repository
            .config::<kxed_plugins::auth::AuthConfig>()
            .is_err()
    );
    assert!(repository.config::<SessionConfig>().is_err());

    let injected = support::injected_secrets("staging").load().unwrap();
    let auth = injected.config::<kxed_plugins::auth::AuthConfig>().unwrap();
    assert!(auth.jwt.secret.is_some());
    assert!(auth.jwt.keys.is_empty());
    injected.config::<SessionConfig>().unwrap();

    let misspelled = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment("stagign")
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false)
        .load();
    assert!(
        matches!(misspelled, Err(ConfigError::MissingEnvironment { .. })),
        "{:?}",
        misspelled.err()
    );
}

#[test]
fn misspelled_stack_keys_fail_closed() {
    let repository = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment("external")
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false)
        .with_override("stack.resource", "external")
        .unwrap()
        .load()
        .unwrap();
    assert!(
        repository
            .config::<kxed_example_plugin_stack::StackConfig>()
            .is_err()
    );
}

fn assert_ready<P: Plugin>(running: &Running) {
    let status = running
        .plugin_statuses()
        .into_iter()
        .find(|status| status.plugin == type_name::<P>())
        .unwrap();
    assert!(status.ready);
    assert_eq!(status.failure_count, 0);
}
