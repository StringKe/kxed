//! 账户表作为 `TwoFactorAccounts` 与 `TotpAccounts`：TOTP 启用只成立一次、step 只用一次、恢复码只用一次，密文与账户 id 绑定。

use super::{account_id, unique};
use crate::auth::{
    hash_recovery_code, recovery_codes, users, AuthError, LoginOptions, LoginStep, SeaOrmAccounts,
    TotpAccounts, TotpSecret, TwoFactorAccounts, TOTP_STEP_SECONDS,
};
use kxed_core::{ExposeSecret, SecretString};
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
    Box::pin(self_service_invalidates_old_credentials(accounts)).await;
    Box::pin(persisted_credentials(accounts, database, alice, password)).await;
}

async fn persisted_credentials(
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
    let LoginStep::Challenge(challenge) = accounts.login(alice, password.clone()).await.unwrap()
    else {
        panic!("an account with TOTP gets a challenge");
    };

    let principal = accounts.verify(&challenge, &codes[0]).await.unwrap();
    assert_eq!(principal.subject, subject);
    let replayed = accounts.verify(&challenge, &codes[0]).await.unwrap_err();
    assert_eq!(replayed.code(), Some("invalid_two_factor"));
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
        LoginStep::Authenticated(_)
    ));
}

pub(super) fn current_code(secret: &str) -> String {
    let now = kxed_core::clock::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    TotpSecret::from_base32(secret)
        .unwrap()
        .code(now.as_secs() as i64 / TOTP_STEP_SECONDS)
}

async fn self_service_invalidates_old_credentials(accounts: &SeaOrmAccounts) {
    let name = unique("totp-self-service");
    let before = accounts
        .register(&name, SecretString::from("correct horse battery"))
        .await
        .unwrap();
    let auth = accounts.auth_sessions();
    let issued = auth
        .issue_token(before.clone(), LoginOptions::default())
        .await
        .unwrap();
    let identity = auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    let setup = accounts.totp_setup();
    let enrollment = setup.begin(&identity, "Acme", &name).await.unwrap();
    let codes = setup
        .confirm(
            &identity,
            &enrollment.setup,
            &current_code(&enrollment.secret),
        )
        .await
        .unwrap();
    assert_eq!(
        auth.authenticate_token(issued.token.expose_secret())
            .await
            .unwrap_err(),
        AuthError::Unauthorized
    );
    assert!(auth.sessions(&before.subject).await.unwrap().is_empty());
    assert_eq!(
        auth.issue_token(before, LoginOptions::default())
            .await
            .err(),
        Some(AuthError::Unauthorized)
    );

    let LoginStep::Challenge(challenge) = accounts
        .login(&name, SecretString::from("correct horse battery"))
        .await
        .unwrap()
    else {
        panic!("TOTP must be required after enrollment");
    };
    assert_eq!(
        accounts
            .verify(&challenge, &current_code(&enrollment.secret))
            .await
            .unwrap_err()
            .code(),
        Some("invalid_two_factor")
    );
    let principal = accounts.verify(&challenge, &codes[0]).await.unwrap();
    assert_eq!(
        accounts
            .verify(&challenge, &codes[0])
            .await
            .unwrap_err()
            .code(),
        Some("invalid_two_factor")
    );
    let issued = auth
        .issue_token(principal.clone(), LoginOptions::default())
        .await
        .unwrap();
    let identity = auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    let fresh = setup.regenerate_recovery_codes(&identity).await.unwrap();
    assert_eq!(
        accounts.security_stamp(&principal.subject).await.unwrap(),
        principal.security_stamp
    );
    assert!(auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .is_ok());
    assert!(!accounts
        .consume_recovery_code(&principal.subject, &codes[1])
        .await
        .unwrap());
    assert!(accounts
        .consume_recovery_code(&principal.subject, &fresh[0])
        .await
        .unwrap());
    assert!(!accounts
        .consume_recovery_code(&principal.subject, &fresh[0])
        .await
        .unwrap());

    setup.disable(&identity).await.unwrap();
    assert_eq!(
        auth.authenticate_token(issued.token.expose_secret())
            .await
            .unwrap_err(),
        AuthError::Unauthorized
    );
    assert!(auth.sessions(&principal.subject).await.unwrap().is_empty());
    assert_eq!(
        auth.issue_token(principal, LoginOptions::default())
            .await
            .err(),
        Some(AuthError::Unauthorized)
    );
    assert_eq!(
        accounts
            .verify(&challenge, &fresh[1])
            .await
            .unwrap_err()
            .code(),
        Some("invalid_login_challenge")
    );
    assert!(!accounts
        .consume_recovery_code(identity.subject(), &fresh[1])
        .await
        .unwrap());
    let LoginStep::Authenticated(after) = accounts
        .login(&name, SecretString::from("correct horse battery"))
        .await
        .unwrap()
    else {
        panic!("TOTP must not be required after disabling");
    };
    setup.disable(&identity).await.unwrap();
    assert_eq!(
        accounts.security_stamp(&after.subject).await.unwrap(),
        after.security_stamp
    );
    let issued = auth
        .issue_token(after, LoginOptions::default())
        .await
        .unwrap();
    assert!(auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .is_ok());
}

/// 密文与账户 id 绑定：复制到另一个账户行后读不出来，按存储损坏返回 503，不会让另一个账户用上它。
async fn moved_secret(accounts: &SeaOrmAccounts, database: &DatabaseConnection, subject: &str) {
    let sealed = accounts
        .find_by_id(account_id(subject))
        .await
        .unwrap()
        .unwrap()
        .totp_secret;
    let other = accounts
        .register(
            &unique("mallory"),
            SecretString::from("correct horse battery"),
        )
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
