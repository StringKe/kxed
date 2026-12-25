//! TOTP 密钥的落库加密合同：采用绑定账户 id 的 `Crypto` 密文，支持 `previous_keys` 轮换重加密。

use super::seaorm::TOTP_KEY;
use crate::livecell::fly::seaorm::totp_vault;
use crate::livecell::{FlyAccountConfig, TotpVault};
use kxed_core::ConfigLoader;
use kxed_core::crypto::{AppConfig, AppKey};
use kxed_core::plugin::ProcessLocalProbe;
use kxed_livecell::fly::seaorm::account::TotpSealer;
use serde_json::{Value, json};

const SECRET: &[u8] = b"totp-secret";
const PREVIOUS_KEY: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

fn app_key_bytes(seed: u8) -> [u8; 64] {
    std::array::from_fn(|i| seed.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8))
}

fn app_key(seed: u8) -> AppKey {
    AppKey::from_bytes(&app_key_bytes(seed)).unwrap()
}

fn configured(overrides: &[(&str, Value)]) -> TotpVault {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, value).unwrap();
    }
    let probe = ProcessLocalProbe::new(loader.load().unwrap(), Vec::new());
    totp_vault(
        &probe.config::<FlyAccountConfig>().unwrap(),
        &probe.config::<AppConfig>().unwrap(),
    )
    .unwrap()
}

#[test]
fn sealed_secrets_open_only_for_the_same_user_and_bytes() {
    let vault = TotpVault::new(app_key(1));
    let sealed = vault.seal(1001, SECRET).unwrap();
    assert_eq!(vault.open(1001, &sealed).unwrap(), SECRET);
    assert_ne!(sealed, vault.seal(1001, SECRET).unwrap());
    assert_eq!(vault.open(1002, &sealed), None);
    assert_eq!(vault.open(1001, &format!("{sealed}A")), None);
    assert_eq!(vault.open(1001, "zz"), None);
    assert_eq!(vault.reseal(1001, &sealed), None);
}

#[test]
fn previous_keys_open_old_secrets_and_reseal_them_under_the_current_key() {
    let sealed = TotpVault::new(app_key(1)).seal(1001, SECRET).unwrap();
    let rotated = TotpVault::new(app_key(2)).with_previous(app_key(1));
    assert_eq!(rotated.open(1001, &sealed).unwrap(), SECRET);
    let fresh = rotated
        .reseal(1001, &sealed)
        .expect("an old secret is resealed");
    assert_eq!(rotated.reseal(1001, &fresh), None);
    let current_only = TotpVault::new(app_key(2));
    assert_eq!(current_only.open(1001, &fresh).unwrap(), SECRET);
    assert_eq!(current_only.open(1001, &sealed), None);
    assert_eq!(rotated.reseal(1002, &sealed), None);
}

#[test]
fn explicit_totp_key_supports_rotation_via_previous_totp_keys() {
    let explicit = [("fly.accounts.totp_key", json!(TOTP_KEY))];
    let vault = configured(&explicit);
    let fresh = vault.seal(1001, SECRET).unwrap();
    assert_eq!(configured(&explicit).open(1001, &fresh).unwrap(), SECRET);

    let rotated = configured(&[
        ("fly.accounts.totp_key", json!(PREVIOUS_KEY)),
        ("fly.accounts.previous_totp_keys", json!([TOTP_KEY])),
    ]);
    assert_eq!(rotated.open(1001, &fresh).unwrap(), SECRET);
    let moved = rotated.reseal(1001, &fresh).expect("moves to the new key");
    assert_eq!(
        configured(&[("fly.accounts.totp_key", json!(PREVIOUS_KEY))])
            .open(1001, &moved)
            .unwrap(),
        SECRET
    );
}

#[test]
fn app_keys_support_rotation_via_previous_keys() {
    let b64 = |seed: u8| {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(app_key_bytes(seed))
    };
    let old_vault = configured(&[("app.key", json!(b64(2)))]);
    let sealed_with_old = old_vault.seal(7, SECRET).unwrap();

    let rotated = configured(&[
        ("app.key", json!(b64(1))),
        ("app.previous_keys", json!([b64(2)])),
    ]);
    assert_eq!(rotated.open(7, &sealed_with_old).unwrap(), SECRET);
    assert_eq!(rotated.open(8, &sealed_with_old), None);

    let fresh = rotated.reseal(7, &sealed_with_old).unwrap();
    assert_eq!(TotpVault::new(app_key(1)).open(7, &fresh).unwrap(), SECRET);
    assert_eq!(
        rotated
            .seal(7, SECRET)
            .map(|sealed| rotated.reseal(7, &sealed)),
        Some(None)
    );
}

/// 轮换主密钥后经 `fly totp rekey` 重加密，仅持新 `AppKey` 的进程可直接解密。
#[tokio::test]
async fn rekey_rewrites_a_row_encrypted_under_a_previous_key() {
    use super::commands::scratch;
    use super::seaorm::{Migrator, PASSWORD, tables};
    use crate::identity::factors::TotpFactor;
    use crate::livecell::FlyIdentityService;
    use crate::livecell::fly::identity_service::identity_tables_from;
    use crate::seaorm::sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
    use crate::seaorm::sea_orm_migration::MigratorTrait;
    use kxed_core::crypto::AppKeyRing;
    use kxed_livecell::fly::account::{AccountAdmin, NewAccount, TotpRekey};

    const RAW_SECRET: &[u8] = b"01234567890123456789";

    let directory = scratch();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("fly.sqlite").display()
    );
    let db = Database::connect(url.as_str()).await.unwrap();
    Migrator::up(&db, None).await.unwrap();

    let old_keyring = AppKeyRing::new(app_key(2), Vec::new());
    let old_service = FlyIdentityService::for_seaorm(db.clone(), old_keyring, "kxed", tables())
        .await
        .unwrap();
    let account = NewAccount {
        username: "erin",
        display_name: "Erin",
        password: PASSWORD,
    };
    let id = old_service.create_user(account).await.unwrap();
    old_service.import_totp(id, RAW_SECRET).await.unwrap();
    let creds_table = identity_tables_from(&tables()).unwrap().user_credentials;
    let stored = |db: crate::seaorm::sea_orm::DatabaseConnection, table: String| async move {
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                format!(
                    "SELECT secret_enc FROM {table} WHERE user_id = ? AND credential_type = 'totp'"
                ),
                [id.into()],
            ))
            .await
            .unwrap()
            .unwrap();
        row.try_get::<Option<String>>("", "secret_enc")
            .unwrap()
            .unwrap()
    };
    let before = stored(db.clone(), creds_table.clone()).await;

    let rotated = AppKeyRing::new(app_key(1), vec![app_key(2)]);
    let service = FlyIdentityService::for_seaorm(db.clone(), rotated, "kxed", tables())
        .await
        .unwrap();
    let report = service.rekey_totp().await.unwrap();
    assert_eq!(
        report,
        TotpRekey {
            rekeyed: 1,
            unreadable: 0
        }
    );
    let rewritten = stored(db.clone(), creds_table.clone()).await;
    assert_ne!(rewritten, before);
    let new_keyring = AppKeyRing::new(app_key(1), Vec::new());
    let aad = TotpFactor::aad_for_user(id);
    let opened = new_keyring
        .decrypt_secret_with_aad(&rewritten, aad.as_bytes())
        .unwrap();
    assert!(!opened.is_empty());
    assert_eq!(service.rekey_totp().await.unwrap(), TotpRekey::default());
    assert_eq!(stored(db, creds_table).await, rewritten);
}
