//! 删除账户：旧 token 随即失效、恢复码一并删掉、同名可以重新注册；`auth user delete` 同样经 `delete_of` 写入，
//! 外键引用时 409，`delete_within` 跟随调用方的事务，事务开在别的库上时 500。

use super::commands::{run, username};
use super::{accounts, password, refused, unique};
use crate::{
    hash_recovery_code, recovery_codes, user_recovery_codes, users, AuthSessions, LoginOptions,
    TotpAccounts, TotpSecret,
};
use kxed_core::command::ParsedArgs;
use kxed_core::testing::RunningPluginHarness;
use kxed_core::{AppCtx, ExposeSecret};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    Set, TransactionTrait,
};
use serde_json::json;

pub(super) async fn contract(running: &RunningPluginHarness, database: &DatabaseConnection) {
    let ctx = running.app().clone();
    let accounts = accounts(running);
    let auth = running.require_state::<AuthSessions>().unwrap();
    let grace = unique("grace");
    let principal = accounts.register(&grace, password()).await.unwrap();
    let id: i64 = principal.subject.parse().unwrap();
    let issued = auth
        .issue_token(principal.clone(), LoginOptions::default())
        .await
        .unwrap();
    let token = issued.token.expose_secret().to_owned();
    let codes = recovery_codes(1).unwrap();
    let hashes = vec![hash_recovery_code(&codes[0]).unwrap().unwrap()];
    let secret = TotpSecret::generate().unwrap();
    assert!(accounts
        .enable_totp(&principal.subject, &secret, 1, hashes)
        .await
        .unwrap());

    assert!(accounts.delete_of(&principal.subject).await.unwrap());
    assert!(
        auth.authenticate_token(&token).await.is_err(),
        "the deleted account's tokens end"
    );
    assert!(auth.sessions(&principal.subject).await.unwrap().is_empty());
    let left = user_recovery_codes::Entity::find()
        .filter(user_recovery_codes::Column::UserId.eq(id))
        .count(database)
        .await
        .unwrap();
    assert_eq!(left, 0, "recovery codes go with the account");
    assert!(!accounts.delete_of(&principal.subject).await.unwrap());
    assert!(!accounts.delete_of("not-an-id").await.unwrap());
    let again = accounts.register(&grace, password()).await.unwrap();
    assert_ne!(again.subject, principal.subject);

    let missing = run(&ctx, &["auth", "user", "delete"], &username("nobody-here"))
        .await
        .unwrap_err();
    assert_eq!(missing.status().as_u16(), 404);
    let deleted = run(&ctx, &["auth", "user", "delete"], &username(&grace))
        .await
        .unwrap();
    let again_id: i64 = again.subject.parse().unwrap();
    assert_eq!(
        deleted.to_json(),
        json!({ "user": again_id, "deleted": true })
    );
    assert!(accounts.find_by_username(&grace).await.unwrap().is_none());
    by_id(&ctx, database).await;
    referenced(running, database).await;
}

/// 规整规则加入之前写入的行按用户名查不到，`--id` 照样能定位并删除。
async fn by_id(ctx: &AppCtx, database: &DatabaseConnection) {
    let stored = format!("\u{ff4b}{}", unique("ken"));
    let row = users::ActiveModel {
        username: Set(stored.clone()),
        password_hash: Set("unused".to_owned()),
        security_stamp: Set("unused".to_owned()),
        disabled: Set(false),
        totp_secret: Set(None),
        totp_last_step: Set(0),
        ..Default::default()
    };
    let id = users::Entity::insert(row)
        .exec(database)
        .await
        .unwrap()
        .last_insert_id;
    let by_name = run(ctx, &["auth", "user", "show"], &username(&stored)).await;
    assert_eq!(by_name.unwrap_err().status().as_u16(), 404);
    let mut target = ParsedArgs::new();
    target.push("id", id.to_string());
    let shown = run(ctx, &["auth", "user", "show"], &target).await.unwrap();
    assert_eq!(shown.to_json()["username"], json!(stored));
    let deleted = run(ctx, &["auth", "user", "delete"], &target)
        .await
        .unwrap();
    assert_eq!(deleted.to_json(), json!({ "user": id, "deleted": true }));
}

/// 业务表经外键引用账户时 409 `account_referenced` 且账户不动；`delete_within` 与业务行同一事务提交或回滚。
async fn referenced(running: &RunningPluginHarness, database: &DatabaseConnection) {
    let accounts = accounts(running);
    let table = "kxed_test_account_refs";
    database
        .execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
        .await
        .unwrap();
    database
        .execute_unprepared(&format!("CREATE TABLE {table} (id BIGINT NOT NULL PRIMARY KEY, user_id BIGINT NOT NULL, FOREIGN KEY (user_id) REFERENCES kxed_users (id))"))
        .await
        .unwrap();
    let ida = accounts.register(&unique("ida"), password()).await.unwrap();
    let insert = format!(
        "INSERT INTO {table} (id, user_id) VALUES (1, {})",
        ida.subject
    );
    database.execute_unprepared(&insert).await.unwrap();
    assert_eq!(
        refused(accounts.delete_of(&ida.subject).await),
        (409, "account_referenced".to_owned())
    );
    assert!(accounts.find(&ida.subject).await.unwrap().is_some());

    let transaction = database.begin().await.unwrap();
    transaction
        .execute_unprepared(&format!("DELETE FROM {table} WHERE id = 1"))
        .await
        .unwrap();
    assert!(accounts
        .delete_within(&transaction, &ida.subject)
        .await
        .unwrap());
    transaction.commit().await.unwrap();
    assert!(accounts.find(&ida.subject).await.unwrap().is_none());

    let kept = accounts
        .register(&unique("jill"), password())
        .await
        .unwrap();
    let transaction = database.begin().await.unwrap();
    assert!(accounts
        .delete_within(&transaction, &kept.subject)
        .await
        .unwrap());
    transaction.rollback().await.unwrap();
    assert!(
        accounts.find(&kept.subject).await.unwrap().is_some(),
        "a rolled back transaction keeps the account"
    );
    database
        .execute_unprepared(&format!("DROP TABLE {table}"))
        .await
        .unwrap();
}

/// 事务开在另一个库上时 `delete_within` 500 `account_transaction_wrong_database`，不在那个库里执行删除，账户不动。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_delete_within_refuses_a_transaction_on_another_database() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("within")));
    let other = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("elsewhere")));
    let mut running = super::harness(&format!("sqlite://{}?mode=rwc", path.display()))
        .boot()
        .await
        .unwrap();
    let accounts = accounts(&running);
    let mona = accounts
        .register(&unique("mona"), password())
        .await
        .unwrap();
    let elsewhere = sea_orm::Database::connect(format!("sqlite://{}?mode=rwc", other.display()))
        .await
        .unwrap();
    let transaction = elsewhere.begin().await.unwrap();
    assert_eq!(
        refused(accounts.delete_within(&transaction, &mona.subject).await),
        (500, "account_transaction_wrong_database".to_owned())
    );
    transaction.rollback().await.unwrap();
    assert!(accounts.find(&mona.subject).await.unwrap().is_some());
    elsewhere.close().await.unwrap();
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(other).unwrap();
}
