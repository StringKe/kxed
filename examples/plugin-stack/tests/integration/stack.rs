use crate::support;
use kxed::plugin::Plugin;
use kxed::prelude::*;
use kxed::{Identity, Running, SecretString};
use kxed_plugin_auth::argon2::{Argon2, PasswordHasher as _};
use kxed_plugin_auth::{AuthPlugin, PasswordVerifier};
use kxed_plugin_authz::{AuthorizationPlugin, AuthorizationService};
use kxed_plugin_cache::{Cache, CachePlugin, CacheValue};
use kxed_plugin_redis::{RedisConfig, RedisPlugin, RedisPool};
use kxed_plugin_seaorm::{DatabaseConfig, DatabaseConnection, SeaOrmPlugin};
use kxed_plugin_security::SecurityPlugin;
use kxed_plugin_session::{SessionConfig, SessionPlugin, SessionStoreLocality, SessionStoreScope};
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
    let config = RuntimeConfig::from_repository(support::repository("test", true)).unwrap();
    let running = kxed_example_plugin_stack::build_app(config)
        .unwrap()
        .start()
        .await
        .unwrap();

    assert_eq!(
        running
            .config::<kxed_example_plugin_stack::AppConfig>()
            .unwrap()
            .name,
        "kxed plugin stack test"
    );
    assert_ready::<SecurityPlugin>(&running);
    assert_ready::<SessionPlugin>(&running);
    assert_ready::<AuthPlugin>(&running);
    assert_ready::<AuthorizationPlugin>(&running);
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
    let identity = Identity::new(kxed::GuardName::new("user").unwrap(), "1001", "test")
        .unwrap()
        .with_tenant("example")
        .unwrap();
    let authorization = running.state::<AuthorizationService>().unwrap();
    assert!(authorization
        .authorize(&identity, "/private", "GET")
        .await
        .unwrap());
    assert!(!authorization
        .authorize(&identity, "/private", "POST")
        .await
        .unwrap());

    let hash = Argon2::default()
        .hash_password(b"correct horse")
        .unwrap()
        .to_string();
    let password = running.state::<PasswordVerifier>().unwrap();
    assert!(password
        .verify(SecretString::from("correct horse"), hash)
        .await
        .unwrap());

    running.shutdown().await.unwrap();
    assert!(cache.get(key).await.unwrap().is_none());
}

#[test]
fn external_config_fails_closed_without_secrets() {
    let repository = support::repository("external", false);
    let app = repository
        .section::<kxed_example_plugin_stack::AppConfig>()
        .unwrap();
    assert!(!app.demo_token_issuer);
    assert!(repository
        .section::<kxed_plugin_auth::AuthConfig>()
        .is_err());
    assert!(repository.section::<DatabaseConfig>().is_err());
    assert!(!repository.section::<RedisConfig>().unwrap().is_configured());
    assert!(repository.section::<SessionConfig>().is_err());
}

#[test]
fn custom_environments_require_injected_secrets() {
    let repository = support::repository("staging", false);
    assert!(repository
        .section::<kxed_plugin_auth::AuthConfig>()
        .is_err());
    assert!(repository.section::<SessionConfig>().is_err());

    let injected = support::injected_secrets_repository("staging");
    let auth = injected.section::<kxed_plugin_auth::AuthConfig>().unwrap();
    assert_eq!(auth.jwt.keys.len(), 1);
    assert_eq!(auth.jwt.keys[0].kid.as_deref(), Some("injected"));
    injected.section::<SessionConfig>().unwrap();

    let misspelled = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment("stagign")
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false)
        .load();
    assert!(
        matches!(
            misspelled,
            Err(kxed::ConfigError::MissingEnvironment { .. })
        ),
        "{:?}",
        misspelled.err()
    );
}

#[test]
fn misspelled_app_keys_fail_closed() {
    let repository = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment("external")
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false)
        .with_override("app.resource", "external")
        .unwrap()
        .load()
        .unwrap();
    assert!(repository
        .section::<kxed_example_plugin_stack::AppConfig>()
        .is_err());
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
