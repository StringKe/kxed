use crate::auth::{AuthPlugin, PasswordCheck, PasswordVerifier, PasswordVerifyError};
use argon2::{Algorithm, Argon2, Params, PasswordHasher as _, Version};
use kxed_core::plugin::PluginManager;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{ConfigLoader, SecretString};

fn stale_hash(password: &str) -> String {
    let params = Params::new(8, 1, 1, Some(Params::DEFAULT_OUTPUT_LEN)).unwrap();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password.as_bytes())
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn a_login_with_stale_parameters_returns_a_hash_with_the_configured_ones() {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let passwords = manager.app_state().require::<PasswordVerifier>().unwrap();
    let password = || SecretString::from("correct horse");
    let stale = stale_hash("correct horse");

    let PasswordCheck::Rehashed(upgraded) = passwords
        .verify_and_upgrade(password(), Some(stale.clone()))
        .await
        .unwrap()
    else {
        panic!("a stale hash with the right password is upgraded");
    };
    assert!(
        upgraded.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
        "{upgraded}"
    );
    assert_eq!(
        passwords
            .verify_and_upgrade(password(), Some(upgraded))
            .await,
        Ok(PasswordCheck::Valid),
        "the upgraded hash is current and verifies"
    );
    let wrong = passwords
        .verify_and_upgrade(SecretString::from("wrong horse"), Some(stale))
        .await
        .unwrap();
    assert_eq!(
        wrong,
        PasswordCheck::Invalid,
        "a wrong password never rehashes"
    );
    assert!(!wrong.is_valid());
    assert_eq!(
        passwords.verify_and_upgrade(password(), None).await,
        Ok(PasswordCheck::Invalid),
        "a missing account runs the placeholder"
    );
    assert_eq!(
        passwords
            .verify_and_upgrade(SecretString::from("p".repeat(1_025)), None)
            .await,
        Err(PasswordVerifyError::InputTooLong)
    );
    manager.shutdown().await.unwrap();
    assert_eq!(
        passwords
            .verify_and_upgrade(password(), Some(stale_hash("correct horse")))
            .await,
        Err(PasswordVerifyError::Unavailable)
    );
}

#[tokio::test]
async fn lowered_parameters_also_count_as_stale() {
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("auth.password.hash_memory_kib", 8)
        .unwrap()
        .with_override("auth.password.hash_iterations", 1)
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let passwords = manager.app_state().require::<PasswordVerifier>().unwrap();
    let current = stale_hash("correct horse");
    assert_eq!(
        passwords
            .verify_and_upgrade(SecretString::from("correct horse"), Some(current))
            .await,
        Ok(PasswordCheck::Valid),
        "m=8,t=1,p=1 is the configured cost here"
    );
    let stronger = Argon2::default()
        .hash_password(b"correct horse")
        .unwrap()
        .to_string();
    let check = passwords
        .verify_and_upgrade(SecretString::from("correct horse"), Some(stronger))
        .await
        .unwrap();
    let lowered = match check {
        PasswordCheck::Rehashed(lowered) => lowered,
        other => panic!("a hash above the configured cost converges to it: {other:?}"),
    };
    assert!(
        lowered.starts_with("$argon2id$v=19$m=8,t=1,p=1$"),
        "{lowered}"
    );
    manager.shutdown().await.unwrap();
}

/// 校验在停机开始前已经接下，生成新哈希时校验池已关：这次登录照常成立，只是不升级。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_whose_rehash_meets_shutdown_stays_valid() {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let passwords = manager.app_state().require::<PasswordVerifier>().unwrap();
    let slow = Params::new(32_768, 1, 1, None).unwrap();
    let stale = Argon2::new(Algorithm::Argon2id, Version::V0x13, slow)
        .hash_password(b"correct horse")
        .unwrap()
        .to_string();
    let worker = passwords.clone();
    let login = tokio::spawn(async move {
        worker
            .verify_and_upgrade(SecretString::from("correct horse"), Some(stale))
            .await
    });
    tokio::time::timeout(EVENT_LIMIT, async {
        while passwords.active_verifications() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    manager.shutdown().await.unwrap();
    assert_eq!(login.await.unwrap(), Ok(PasswordCheck::Valid));
}
