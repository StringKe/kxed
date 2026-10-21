//! 删除账户：旧 token 随即失效、恢复码一并删掉、同名可以重新注册；`auth user delete` 同样经 `delete_user` 写入，
//! 外键引用时 409，`delete_user_within` 跟随调用方的事务，事务开在别的库上时 500。

use super::commands::{registration, run, username};
use super::confirm::signed_in;
use super::{account_id, accounts, password, refused, unique};
use crate::{
    hash_recovery_code, recovery_codes, user_recovery_codes, users, AuthSessions, LoginOptions,
    SeaOrmAccounts, TotpAccounts, TotpSecret,
};
use kxed_core::command::ParsedArgs;
use kxed_core::testing::RunningPluginHarness;
use kxed_core::{AppCtx, ExposeSecret, GuardName, Identity};
use sea_orm::sea_query::Expr;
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

    assert!(accounts.delete_user(id).await.unwrap());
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
    assert!(!accounts.delete_user(id).await.unwrap());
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
    confirmed_target(&ctx, &accounts, database).await;
    referenced(running, database).await;
    within_by_identity(running, database).await;
}

/// 确认提示之后账户被改名、同名账户被新建时，`run` 删的仍是 `target` 解析到并写进提示的那一行。
async fn confirmed_target(ctx: &AppCtx, accounts: &SeaOrmAccounts, database: &DatabaseConnection) {
    let name = unique("olga");
    let first = accounts.register(&name, password()).await.unwrap();
    let first_id: i64 = first.subject.parse().unwrap();
    let registration = registration(&["auth", "user", "delete"]);
    let mut parsed = (registration.parse)(&username(&name)).unwrap();
    (registration.check)(&*parsed, ctx).await.unwrap();
    let shown = (registration.target)(&mut *parsed, ctx).await.unwrap();
    assert_eq!(shown, Some(format!("user {first_id} {name:?}")));
    users::Entity::update_many()
        .col_expr(users::Column::Username, Expr::val(unique("olga-renamed")))
        .filter(users::Column::Id.eq(first_id))
        .exec(database)
        .await
        .unwrap();
    let second = accounts.register(&name, password()).await.unwrap();
    let deleted = (registration.run)(parsed, ctx.clone()).await.unwrap();
    assert_eq!(
        deleted.to_json(),
        json!({ "user": first_id, "deleted": true })
    );
    assert!(accounts.find_by_id(first_id).await.unwrap().is_none());
    let kept = accounts.find_by_username(&name).await.unwrap().unwrap();
    assert_eq!(
        kept.id.to_string(),
        second.subject,
        "the account that took the name afterwards stays"
    );
}

/// 事务内注销当前登录者：别的 guard 的身份 401，事务里没有删除，提交后账户仍在；缺省 guard 的身份删掉自己的账户。
async fn within_by_identity(running: &RunningPluginHarness, database: &DatabaseConnection) {
    let accounts = accounts(running);
    let own = signed_in(running, &unique("nora")).await;
    let partner = GuardName::new("partner").unwrap();
    let foreign = Identity::new(partner, own.subject(), "token").unwrap();
    let transaction = database.begin().await.unwrap();
    assert_eq!(
        refused(accounts.delete_current_within(&transaction, &foreign).await).0,
        401
    );
    transaction.commit().await.unwrap();
    assert!(
        accounts
            .find_by_id(account_id(own.subject()))
            .await
            .unwrap()
            .is_some(),
        "the account is untouched"
    );
    let transaction = database.begin().await.unwrap();
    assert!(accounts
        .delete_current_within(&transaction, &own)
        .await
        .unwrap());
    transaction.commit().await.unwrap();
    assert_eq!(refused(accounts.current(&own).await).0, 401);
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

/// 业务表经外键引用账户时 409 `account_referenced` 且账户不动；`delete_user_within` 与业务行同一事务提交或回滚。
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
    let ida = account_id(&ida.subject);
    let insert = format!("INSERT INTO {table} (id, user_id) VALUES (1, {ida})");
    database.execute_unprepared(&insert).await.unwrap();
    assert_eq!(
        refused(accounts.delete_user(ida).await),
        (409, "account_referenced".to_owned())
    );
    assert!(accounts.find_by_id(ida).await.unwrap().is_some());

    let transaction = database.begin().await.unwrap();
    transaction
        .execute_unprepared(&format!("DELETE FROM {table} WHERE id = 1"))
        .await
        .unwrap();
    assert!(accounts
        .delete_user_within(&transaction, ida)
        .await
        .unwrap());
    transaction.commit().await.unwrap();
    assert!(accounts.find_by_id(ida).await.unwrap().is_none());

    let kept = accounts
        .register(&unique("jill"), password())
        .await
        .unwrap();
    let kept = account_id(&kept.subject);
    let transaction = database.begin().await.unwrap();
    assert!(accounts
        .delete_user_within(&transaction, kept)
        .await
        .unwrap());
    transaction.rollback().await.unwrap();
    assert!(
        accounts.find_by_id(kept).await.unwrap().is_some(),
        "a rolled back transaction keeps the account"
    );
    database
        .execute_unprepared(&format!("DROP TABLE {table}"))
        .await
        .unwrap();
}

/// 事务开在另一个库上时 `delete_user_within` 500 `account_transaction_database_mismatch`，不在那个库里执行删除，账户不动。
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
    let mona = account_id(&mona.subject);
    let elsewhere = sea_orm::Database::connect(format!("sqlite://{}?mode=rwc", other.display()))
        .await
        .unwrap();
    let transaction = elsewhere.begin().await.unwrap();
    assert_eq!(
        refused(accounts.delete_user_within(&transaction, mona).await),
        (500, "account_transaction_database_mismatch".to_owned())
    );
    transaction.rollback().await.unwrap();
    assert!(accounts.find_by_id(mona).await.unwrap().is_some());
    elsewhere.close().await.unwrap();
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(other).unwrap();
}
