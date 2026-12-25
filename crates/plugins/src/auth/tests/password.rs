use crate::auth::{AuthPlugin, PasswordVerifier, PasswordVerifyError};
use argon2::{Algorithm, Argon2, Params, PasswordHasher as _, Version};
use kxed_core::plugin::{PluginManager, PluginPhase};
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{ConfigLoader, SecretString};
use std::time::Duration;

#[tokio::test]
async fn argon2_verification_is_correct_and_bounded() {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let verifier = manager.app_state().require::<PasswordVerifier>().unwrap();
    let hash = Argon2::default()
        .hash_password(b"correct horse")
        .unwrap()
        .to_string();

    assert!(
        verifier
            .verify(SecretString::from("correct horse"), hash.clone())
            .await
            .unwrap()
    );
    assert!(
        !verifier
            .verify(SecretString::from("wrong password"), hash.clone())
            .await
            .unwrap()
    );

    let excessive_work = hash.replacen("m=19456", "m=999999", 1);
    assert_eq!(
        verifier
            .verify(SecretString::from("correct horse"), excessive_work)
            .await,
        Err(PasswordVerifyError::HashRejected)
    );

    let invalid_parameters = hash.replacen("m=19456", "m=8", 1).replacen("p=1", "p=2", 1);
    assert_eq!(
        verifier
            .verify(SecretString::from("correct horse"), invalid_parameters)
            .await,
        Err(PasswordVerifyError::HashRejected)
    );

    let oversized = "p".repeat(1_025);
    assert_eq!(
        verifier.verify(SecretString::from(oversized), hash).await,
        Err(PasswordVerifyError::InputTooLong)
    );
    manager.shutdown().await.unwrap();
    assert_eq!(
        verifier
            .verify(SecretString::from("correct horse"), "invalid".into())
            .await,
        Err(PasswordVerifyError::Unavailable)
    );
}

#[tokio::test]
async fn generated_hashes_use_the_configured_parameters_and_verify() {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let passwords = manager.app_state().require::<PasswordVerifier>().unwrap();
    let hash = passwords
        .hash(SecretString::from("correct horse"))
        .await
        .unwrap();
    assert!(
        hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
        "{hash}"
    );
    assert_ne!(
        hash,
        passwords
            .hash(SecretString::from("correct horse"))
            .await
            .unwrap(),
        "every hash carries its own salt"
    );
    assert!(
        passwords
            .verify(SecretString::from("correct horse"), hash.clone())
            .await
            .unwrap()
    );
    assert!(
        !passwords
            .verify(SecretString::from("wrong horse"), hash)
            .await
            .unwrap()
    );
    assert_eq!(
        passwords.hash(SecretString::from("p".repeat(1_025))).await,
        Err(PasswordVerifyError::InputTooLong)
    );
    manager.shutdown().await.unwrap();
    assert_eq!(
        passwords.hash(SecretString::from("after shutdown")).await,
        Err(PasswordVerifyError::Unavailable)
    );
}

#[test]
fn hash_parameters_must_stay_within_the_verification_limits() {
    for (path, value) in [
        ("auth.password.hash_memory_kib", 65_537),
        ("auth.password.hash_iterations", 11),
        ("auth.password.hash_parallelism", 0),
    ] {
        let loaded = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap()
            .config::<crate::auth::AuthConfig>();
        assert!(loaded.is_err(), "{path}={value}");
    }
}

#[tokio::test]
async fn a_missing_account_runs_a_placeholder_with_the_stored_hash_parameters() {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let verifier = manager.app_state().require::<PasswordVerifier>().unwrap();
    assert_eq!(verifier.placeholder_params(), Params::default());
    assert!(
        !verifier
            .verify_or_placeholder(SecretString::from("correct horse"), None)
            .await
            .unwrap()
    );

    let params = Params::new(8, 1, 1, Some(Params::DEFAULT_OUTPUT_LEN)).unwrap();
    let hash = Argon2::new(Algorithm::Argon2id, Version::V0x13, params.clone())
        .hash_password(b"correct horse")
        .unwrap()
        .to_string();
    assert!(
        verifier
            .verify_or_placeholder(SecretString::from("correct horse"), Some(hash))
            .await
            .unwrap()
    );
    assert_eq!(verifier.placeholder_params(), params);
    assert!(
        !verifier
            .verify_or_placeholder(SecretString::from("correct horse"), None)
            .await
            .unwrap()
    );
    assert_eq!(
        verifier
            .verify_or_placeholder(SecretString::from("p".repeat(1_025)), None)
            .await,
        Err(PasswordVerifyError::InputTooLong)
    );
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn invalid_jwt_key_errors_never_disclose_key_material() {
    let secret = "short-and-not-base64-secret";
    let repository = ConfigLoader::testing()
        .with_override("auth.jwt.enabled", true)
        .unwrap()
        .with_override("auth.jwt.issuers", ["https://issuer.example"])
        .unwrap()
        .with_override("auth.jwt.audiences", ["api"])
        .unwrap()
        .with_override(
            "auth.jwt.keys",
            [serde_json::json!({
                "kid": null,
                "algorithm": "HS256",
                "material": {"format": "hmac_base64", "value": secret}
            })],
        )
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    let error = manager.boot().await.unwrap_err();
    let message = error.to_string();
    assert!(message.contains("JWT verification key"));
    assert!(!message.contains(secret));
    assert!(error.is_configuration(), "{message}");
    assert!(matches!(
        error,
        kxed_core::plugin::PluginError::Lifecycle {
            phase: PluginPhase::Build,
            ..
        }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capacity_rejects_waiters_and_shutdown_owns_cancelled_callers() {
    let mut manager = PluginManager::new();
    let repository = ConfigLoader::testing()
        .with_override("auth.password.max_concurrency", 1)
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(repository).unwrap();
    manager.set_shutdown_timeout(Duration::from_millis(1));
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let verifier = manager.app_state().require::<PasswordVerifier>().unwrap();
    let expensive = Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65_536, 3, 1, None).unwrap(),
    );
    let hash = expensive
        .hash_password(b"lifecycle password")
        .unwrap()
        .to_string();
    let worker = verifier.clone();
    let worker_hash = hash.clone();
    let verification = tokio::spawn(async move {
        worker
            .verify(SecretString::from("lifecycle password"), worker_hash)
            .await
    });
    tokio::time::timeout(EVENT_LIMIT, async {
        while verifier.active_verifications() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    assert_eq!(
        verifier
            .verify(SecretString::from("queued password"), hash)
            .await,
        Err(PasswordVerifyError::Busy)
    );
    verification.abort();
    assert!(verification.await.unwrap_err().is_cancelled());
    let error = manager.shutdown().await.unwrap_err();
    assert!(error.to_string().contains("tasks exceeded"), "{error}");
    assert_eq!(
        verifier
            .verify(SecretString::from("closed"), "invalid".into())
            .await,
        Err(PasswordVerifyError::Unavailable)
    );
    tokio::time::timeout(EVENT_LIMIT, async {
        while verifier.active_verifications() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("accepted Argon2 work must finish within its configured hard limits");
}
