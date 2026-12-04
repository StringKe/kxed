//! TOTP 密钥的落库加密合同：当前格式为绑定账户 id 的 `Crypto` 密文，同时支持读取 `hex(nonce || AES-256-GCM)` 密文并在两步验证或 `fly totp rekey` 时重加密。

use super::seaorm::TOTP_KEY;
use crate::livecell::fly::seaorm::totp_vault;
use crate::livecell::{FlyAccountConfig, TotpVault};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use kxed_core::crypto::{AppConfig, AppKey};
use kxed_core::plugin::ProcessLocalProbe;
use kxed_core::ConfigLoader;
use kxed_livecell::fly::seaorm::account::TotpSealer;
use serde_json::{json, Value};

/// 以 `TOTP_KEY` 与用户 1001 按 `hex(nonce || AES-256-GCM)` 格式加密 `totp-secret` 的固定向量。
const LEGACY_SEALED: &str =
    "5ea0da17000478741fa41e14194792eb94f21d60dd740c6d736aaac96b34b42c2e76938b56e816";
const SECRET: &[u8] = b"totp-secret";
const PREVIOUS_KEY: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

fn app_key_bytes(seed: u8) -> [u8; 64] {
    std::array::from_fn(|i| seed.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8))
}

fn app_key(seed: u8) -> AppKey {
    AppKey::from_bytes(&app_key_bytes(seed)).unwrap()
}

fn key_bytes(hex: &str) -> [u8; 32] {
    let mut bytes = [0; 32];
    const_hex::decode_to_slice(hex, &mut bytes).unwrap();
    bytes
}

/// `hex(nonce || AES-256-GCM)` 格式加密：12 字节 nonce，AAD 为 `kxed-fly:totp:{user}`。
fn legacy_seal(key: [u8; 32], user: i64, plaintext: &[u8]) -> String {
    let nonce = [5u8; 12];
    let aad = format!("kxed-fly:totp:{user}");
    let payload = Payload {
        msg: plaintext,
        aad: aad.as_bytes(),
    };
    let ciphertext = Aes256Gcm::new(&key.into())
        .encrypt(&nonce.into(), payload)
        .unwrap();
    const_hex::encode([nonce.to_vec(), ciphertext].concat())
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
fn legacy_secrets_are_read_back_and_rewritten_in_the_new_format() {
    let key = key_bytes(TOTP_KEY);
    let vault = TotpVault::new(app_key(1)).with_legacy_key(key);
    assert_eq!(vault.open(1001, LEGACY_SEALED).unwrap(), SECRET);
    assert_eq!(
        vault.open(1001, &legacy_seal(key, 1001, SECRET)).unwrap(),
        SECRET
    );
    assert_eq!(vault.open(1002, LEGACY_SEALED), None, "bound to the user");
    assert_eq!(vault.open(1001, &LEGACY_SEALED[..30]), None);

    let fresh = vault
        .reseal(1001, LEGACY_SEALED)
        .expect("legacy is rewritten");
    assert_ne!(fresh, LEGACY_SEALED);
    assert_eq!(vault.reseal(1001, &fresh), None);
    let without_legacy = TotpVault::new(app_key(1));
    assert_eq!(without_legacy.open(1001, &fresh).unwrap(), SECRET);
    assert_eq!(without_legacy.open(1001, LEGACY_SEALED), None);
    assert_eq!(vault.reseal(1002, LEGACY_SEALED), None);
}

#[test]
fn an_explicit_totp_key_encrypts_and_stays_the_legacy_key() {
    let explicit = [("fly.accounts.totp_key", json!(TOTP_KEY))];
    let vault = configured(&explicit);
    assert_eq!(vault.open(1001, LEGACY_SEALED).unwrap(), SECRET);
    let fresh = vault.reseal(1001, LEGACY_SEALED).unwrap();
    assert_eq!(configured(&explicit).open(1001, &fresh).unwrap(), SECRET);

    let rotated = configured(&[
        ("fly.accounts.totp_key", json!(PREVIOUS_KEY)),
        ("fly.accounts.previous_totp_keys", json!([TOTP_KEY])),
    ]);
    assert_eq!(
        rotated.open(1001, &fresh).unwrap(),
        SECRET,
        "new format under the previous key"
    );
    assert_eq!(
        rotated.open(1001, LEGACY_SEALED).unwrap(),
        SECRET,
        "legacy under the previous key"
    );
    let moved = rotated.reseal(1001, &fresh).expect("moves to the new key");
    assert_eq!(
        configured(&[("fly.accounts.totp_key", json!(PREVIOUS_KEY))])
            .open(1001, &moved)
            .unwrap(),
        SECRET
    );
}

#[test]
fn without_a_totp_key_app_keys_encrypt_and_their_derived_keys_open_legacy() {
    let current = app_key(1);
    let previous = app_key(2);
    let derived = |key: &AppKey| {
        let mut bytes = [0; 32];
        key.derive("fly totp", &mut bytes);
        bytes
    };
    let b64 = |seed: u8| {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(app_key_bytes(seed))
    };
    let overrides = [
        ("app.key", json!(b64(1))),
        ("app.previous_keys", json!([b64(2)])),
    ];
    let vault = configured(&overrides);

    let from_current = legacy_seal(derived(&current), 7, SECRET);
    let from_previous = legacy_seal(derived(&previous), 7, SECRET);
    assert_eq!(vault.open(7, &from_current).unwrap(), SECRET);
    assert_eq!(vault.open(7, &from_previous).unwrap(), SECRET);
    assert_eq!(vault.open(8, &from_current), None);

    let fresh = vault.reseal(7, &from_previous).unwrap();
    assert_eq!(TotpVault::new(current).open(7, &fresh).unwrap(), SECRET);
    assert_eq!(
        vault.seal(7, SECRET).map(|sealed| vault.reseal(7, &sealed)),
        Some(None)
    );
}

/// `hex(nonce || AES-256-GCM)` 存量行经 `fly totp rekey` 重加密后，仅持 `AppKey` 的进程可直接解密。
#[tokio::test]
async fn rekey_rewrites_a_row_stored_by_the_previous_release() {
    use super::commands::scratch;
    use super::seaorm::{Migrator, PASSWORD};
    use crate::seaorm::sea_orm::sea_query::Expr;
    use crate::seaorm::sea_orm::{ColumnTrait, Database, EntityTrait, QueryFilter};
    use crate::seaorm::sea_orm_migration::MigratorTrait;
    use kxed_livecell::fly::account::{NewAccount, TotpRekey};
    use kxed_livecell::fly::seaorm::account::tables::user;
    use kxed_livecell::fly::seaorm::account::PasswordParams;
    use kxed_livecell::fly::seaorm::SeaOrmAccountService;

    let directory = scratch();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("fly.sqlite").display()
    );
    let db = Database::connect(url.as_str()).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let key = key_bytes(TOTP_KEY);
    let upgraded = TotpVault::new(app_key(1)).with_legacy_key(key);
    let service = SeaOrmAccountService::new(db.clone(), upgraded, "kxed")
        .await
        .unwrap()
        .with_password_params(PasswordParams::new(8, 1, 1, None).unwrap());
    let account = NewAccount {
        username: "erin",
        display_name: "Erin",
        password: PASSWORD,
    };
    let id = service.create_user(account).await.unwrap();
    service.import_totp(id, SECRET).await.unwrap();
    let stored = |db| async move {
        let row = user::Entity::find_by_id(id).one(&db).await.unwrap();
        row.unwrap().totp_secret.unwrap()
    };
    let legacy = legacy_seal(key, id, SECRET);
    user::Entity::update_many()
        .col_expr(user::Column::TotpSecret, Expr::val(legacy.clone()))
        .filter(user::Column::Id.eq(id))
        .exec(&db)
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
    let rewritten = stored(db.clone()).await;
    assert_ne!(rewritten, legacy);
    assert_eq!(
        TotpVault::new(app_key(1)).open(id, &rewritten).unwrap(),
        SECRET
    );
    assert_eq!(service.rekey_totp().await.unwrap(), TotpRekey::default());
    assert_eq!(stored(db).await, rewritten);
}
