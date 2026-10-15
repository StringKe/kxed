//! 删除账户：旧 token 随即失效、恢复码一并删掉、同名可以重新注册；`auth user delete` 经同一个方法写入。

use super::commands::{run, username};
use super::{accounts, password, unique};
use crate::{
    hash_recovery_code, recovery_codes, user_recovery_codes, AuthSessions, LoginOptions,
    TotpAccounts, TotpSecret,
};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::ExposeSecret;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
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

    assert!(accounts.delete(&principal.subject).await.unwrap());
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
    assert!(!accounts.delete(&principal.subject).await.unwrap());
    assert!(!accounts.delete("not-an-id").await.unwrap());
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
}
