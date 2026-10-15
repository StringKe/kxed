//! 账户表作为 `SecondFactorAccounts` 与 `TotpAccounts`：TOTP 启用只成立一次、step 只用一次、恢复码只用一次，密文与账户 id 绑定。

use super::{account_id, password, unique, KEY};
use crate::{
    hash_recovery_code, recovery_codes, users, AccountLogin, AuthError, SeaOrmAccounts,
    SecondFactorAccounts, TotpAccounts, TotpSecret, TwoFactorLogin,
};
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::{GuardName, SecretString};
use kxed_plugin_security::RateLimiter;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

fn hashes(codes: &[String]) -> Vec<String> {
    codes
        .iter()
        .map(|code| hash_recovery_code(code).unwrap().unwrap())
        .collect()
}

pub(super) async fn contract(
    accounts: &SeaOrmAccounts,
    database: &DatabaseConnection,
    alice: &str,
    password: SecretString,
) {
    let found = accounts.find_by_username(alice).await.unwrap().unwrap();
    let subject = found.id.to_string();
    let secret = TotpSecret::generate().unwrap();
    let codes = recovery_codes(2).unwrap();
    assert!(accounts.totp(&subject).await.unwrap().is_none());
    assert!(!accounts
        .consume_recovery_code(&subject, &codes[0])
        .await
        .unwrap());
    assert!(!accounts
        .replace_recovery_codes(&subject, hashes(&codes))
        .await
        .unwrap());
    assert!(
        !accounts.advance_totp(&subject, 1).await.unwrap(),
        "no step advances without TOTP"
    );

    let (first, second) = tokio::join!(
        accounts.enable_totp(&subject, &secret, 100, hashes(&codes)),
        accounts.enable_totp(&subject, &secret, 100, hashes(&codes)),
    );
    assert!(
        first.unwrap() ^ second.unwrap(),
        "concurrent confirmations enable once"
    );
    let stored = accounts.totp(&subject).await.unwrap().unwrap();
    assert_eq!(stored.secret.as_bytes(), secret.as_bytes());
    assert_eq!(stored.last_step, Some(100));
    assert!(!accounts.advance_totp(&subject, 100).await.unwrap());
    assert!(accounts.advance_totp(&subject, 101).await.unwrap());
    assert!(
        !accounts.advance_totp(&subject, 101).await.unwrap(),
        "a step is used once"
    );
    let AccountLogin::Challenge(pending) = accounts.login(alice, password.clone()).await.unwrap()
    else {
        panic!("an account with TOTP gets a challenge");
    };

    let login = TwoFactorLogin::new(
        Signer::new(AppKey::from_bytes(&[KEY; MIN_APP_KEY_BYTES]).unwrap()),
        &GuardName::new("user").unwrap(),
        RateLimiter::process_local(),
    );
    let challenge = login.challenge(&pending).unwrap();
    let principal = login
        .open(&challenge)
        .unwrap()
        .verify(accounts, &codes[0])
        .await
        .unwrap();
    assert_eq!(principal.subject, subject);
    let (again, other) = tokio::join!(
        accounts.consume_recovery_code(&subject, &codes[0]),
        accounts.consume_recovery_code(&subject, &codes[1]),
    );
    assert!(!again.unwrap(), "a used recovery code is gone");
    assert!(other.unwrap());
    assert!(!accounts
        .consume_recovery_code(&subject, &codes[1])
        .await
        .unwrap());
    let fresh = recovery_codes(1).unwrap();
    assert!(accounts
        .replace_recovery_codes(&subject, hashes(&fresh))
        .await
        .unwrap());
    assert!(accounts
        .consume_recovery_code(&subject, &fresh[0])
        .await
        .unwrap());

    moved_secret(accounts, database, &subject).await;
    accounts.disable_totp(&subject).await.unwrap();
    assert!(accounts.totp(&subject).await.unwrap().is_none());
    assert!(!accounts.advance_totp(&subject, 200).await.unwrap());
    assert!(matches!(
        accounts.login(alice, password).await.unwrap(),
        AccountLogin::Authenticated(_)
    ));
}

/// 密文与账户 id 绑定：复制到另一个账户行后读不出来，按存储损坏返回 503，不会让另一个账户用上它。
async fn moved_secret(accounts: &SeaOrmAccounts, database: &DatabaseConnection, subject: &str) {
    let sealed = accounts
        .find_of(account_id(subject))
        .await
        .unwrap()
        .unwrap()
        .totp_secret;
    let other = accounts
        .register(&unique("mallory"), password())
        .await
        .unwrap();
    users::Entity::update_many()
        .col_expr(users::Column::TotpSecret, Expr::val(sealed))
        .filter(users::Column::Id.eq(other.subject.parse::<i64>().unwrap()))
        .exec(database)
        .await
        .unwrap();
    assert_eq!(
        accounts.totp(&other.subject).await.err(),
        Some(AuthError::Unavailable)
    );
}
