//! 登录的三条附加合同：用户名按小写规整、`LOGIN_QUOTA` 计数、过时参数的哈希写回且不覆盖并发改密。

use super::{accounts, password, refused, unique};
use crate::{users, AccountLogin, SeaOrmAccounts, LOGIN_QUOTA};
use argon2::{Algorithm, Argon2, Params, PasswordHasher as _, Version};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::SecretString;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

pub(super) async fn contract(running: &RunningPluginHarness, database: &DatabaseConnection) {
    let accounts = accounts(running);
    case_insensitive(&accounts).await;
    quota(&accounts).await;
    rehash(&accounts, database).await;
}

/// 只差大小写的用户名是同一个账户：结论不随 PostgreSQL、MySQL、TiDB 或 SQLite 的排序规则变化。
async fn case_insensitive(accounts: &SeaOrmAccounts) {
    let name = unique("carol");
    let mixed = name.replacen('c', "C", 1);
    let created = accounts.register(&mixed, password()).await.unwrap();
    let stored = accounts.find(&created.subject).await.unwrap().unwrap();
    assert_eq!(stored.username, name, "usernames are stored lowercase");
    assert_eq!(
        refused(accounts.register(&name, password()).await),
        (409, "username_taken".to_owned())
    );
    let upper = name.to_uppercase();
    let AccountLogin::Authenticated(signed) = accounts.login(&upper, password()).await.unwrap()
    else {
        panic!("an account without TOTP signs in with the password alone");
    };
    assert_eq!(signed.subject, created.subject);
    let found = accounts.find_by_username(&upper).await.unwrap().unwrap();
    assert_eq!(found.id.to_string(), created.subject);
}

/// 每次登录先计一次额度，不论用户名是否存在；满额 429 `rate_limited` 时连正确密码也不校验，成功登录清零。
async fn quota(accounts: &SeaOrmAccounts) {
    let dave = unique("dave");
    accounts.register(&dave, password()).await.unwrap();
    let wrong = || SecretString::from("wrong horse");
    for _ in 1..LOGIN_QUOTA.burst() {
        assert_eq!(
            refused(accounts.login(&dave, wrong()).await),
            (401, "invalid_credentials".to_owned())
        );
    }
    assert!(accounts.login(&dave, password()).await.is_ok());
    for _ in 0..LOGIN_QUOTA.burst() {
        assert_eq!(
            refused(accounts.login(&dave, wrong()).await),
            (401, "invalid_credentials".to_owned())
        );
    }
    assert_eq!(
        refused(accounts.login(&dave, password()).await),
        (429, "rate_limited".to_owned())
    );
    let ghost = unique("ghost");
    for _ in 0..LOGIN_QUOTA.burst() {
        assert_eq!(
            refused(accounts.login(&ghost, wrong()).await),
            (401, "invalid_credentials".to_owned())
        );
    }
    assert_eq!(
        refused(accounts.login(&ghost.to_uppercase(), wrong()).await),
        (429, "rate_limited".to_owned()),
        "an unknown username is counted under its normalized form"
    );
}

/// harness 的参数是 m=8；m=16 的哈希算过时，登录成功后以旧哈希为条件写回当前参数的哈希。
fn stale_hash(password: &str) -> String {
    let params = Params::new(16, 1, 1, Some(Params::DEFAULT_OUTPUT_LEN)).unwrap();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password.as_bytes())
        .unwrap()
        .to_string()
}

async fn set_hash(database: &DatabaseConnection, id: i64, hash: String) {
    users::Entity::update_many()
        .col_expr(users::Column::PasswordHash, Expr::val(hash))
        .filter(users::Column::Id.eq(id))
        .exec(database)
        .await
        .unwrap();
}

async fn rehash(accounts: &SeaOrmAccounts, database: &DatabaseConnection) {
    let erin = unique("erin");
    let created = accounts.register(&erin, password()).await.unwrap();
    let id: i64 = created.subject.parse().unwrap();
    let stale = stale_hash("correct horse battery");
    set_hash(database, id, stale.clone()).await;
    assert!(accounts.login(&erin, password()).await.is_ok());
    let upgraded = accounts.find(&created.subject).await.unwrap().unwrap();
    assert!(
        upgraded.password_hash.contains("$m=8,t=1,p=1$"),
        "{}",
        upgraded.password_hash
    );

    // 写回以旧哈希为条件：无论与改密怎样交错，改过的密码都不会被升级写回覆盖。
    set_hash(database, id, stale).await;
    let changed = SecretString::from("battery staple horse");
    let (signed_in, renewed) = tokio::join!(
        accounts.login(&erin, password()),
        accounts.change_password(&created.subject, changed.clone()),
    );
    renewed.unwrap();
    let _ = signed_in;
    assert!(accounts.login(&erin, changed).await.is_ok());
    assert_eq!(
        refused(accounts.login(&erin, password()).await),
        (401, "invalid_credentials".to_owned())
    );
}
