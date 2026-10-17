//! 轮换 `app.key`：旧 key 加密的 TOTP 密钥在本人通过两步验证时写回，其余由 `auth totp rekey` 重新加密，删掉旧 key 后仍能通过两步验证。

use super::commands::run;
use super::{accounts, harness, keyed, password, unique, KEY};
use crate::{
    users, AccountLogin, AppCtxAuth, SeaOrmAccounts, TotpAccounts, TotpSecret, TwoFactorAccounts,
    TOTP_STEP_SECONDS,
};
use kxed_core::command::ParsedArgs;
use kxed_core::testing::RunningPluginHarness;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

const NEW_KEY: u8 = 9;

fn current_step() -> i64 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    i64::try_from(seconds).unwrap() / TOTP_STEP_SECONDS
}

/// 注册并以 step 1 启用 TOTP，返回 subject 与密钥。
async fn enrolled(accounts: &SeaOrmAccounts, name: &str) -> (String, TotpSecret) {
    let subject = accounts.register(name, password()).await.unwrap().subject;
    let secret = TotpSecret::generate().unwrap();
    assert!(accounts
        .enable_totp(&subject, &secret, 1, Vec::new())
        .await
        .unwrap());
    (subject, secret)
}

/// 经两步登录的第二步签发，证明账户表此刻能用已配置的 key 验 two-factor 码。
async fn pass_two_factor(running: &RunningPluginHarness, name: &str, secret: &TotpSecret) {
    let accounts = accounts(running);
    let AccountLogin::Challenge(pending) = accounts.login(name, password()).await.unwrap() else {
        panic!("an account with TOTP gets a challenge");
    };
    let login = running.app().two_factor_login().unwrap();
    let challenge = login.challenge(&pending).unwrap();
    let code = secret.code(current_step());
    let principal = login
        .open(&challenge)
        .unwrap()
        .verify(&accounts, &code)
        .await
        .unwrap();
    assert_eq!(principal.subject, pending.subject);
}

async fn sealed(database: &DatabaseConnection, subject: &str) -> Option<String> {
    users::Entity::find_by_id(subject.parse::<i64>().unwrap())
        .one(database)
        .await
        .unwrap()
        .unwrap()
        .totp_secret
}

async fn rekey(running: &RunningPluginHarness) -> serde_json::Value {
    let ctx = running.app().clone();
    let ran = run(&ctx, &["auth", "totp", "rekey"], &ParsedArgs::new()).await;
    ran.unwrap().to_json()
}

pub(super) async fn contract(url: &str) {
    let mut running = harness(url).boot().await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    crate::accounts::drop_tables(&database).await.unwrap();
    SeaOrmAccounts::migrate(&database).await.unwrap();
    let old = accounts(&running);
    let (anna, betty, carol) = (unique("anna"), unique("betty"), unique("carol"));
    let (anna_id, anna_secret) = enrolled(&old, &anna).await;
    let (betty_id, betty_secret) = enrolled(&old, &betty).await;
    let (carol_id, _) = enrolled(&old, &carol).await;
    users::Entity::update_many()
        .col_expr(users::Column::TotpSecret, Expr::val("not a sealed secret"))
        .filter(users::Column::Id.eq(carol_id.parse::<i64>().unwrap()))
        .exec(&*database)
        .await
        .unwrap();
    running.shutdown().await.unwrap();

    let mut running = keyed(url, NEW_KEY, &[KEY]).boot().await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let before = sealed(&database, &anna_id).await;
    pass_two_factor(&running, &anna, &anna_secret).await;
    assert_ne!(
        sealed(&database, &anna_id).await,
        before,
        "passing two-factor login re-encrypts the secret under the current key"
    );
    assert_eq!(
        rekey(&running).await,
        json!({ "rekeyed": 1, "unreadable": 1 })
    );
    let rekeyed = accounts(&running);
    let carol_id: i64 = carol_id.parse().unwrap();
    assert!(rekeyed.reset_totp(carol_id).await.unwrap());
    assert_eq!(
        rekey(&running).await,
        json!({ "rekeyed": 0, "unreadable": 0 })
    );
    running.shutdown().await.unwrap();

    let mut running = keyed(url, NEW_KEY, &[]).boot().await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let current = accounts(&running);
    let stored = current.totp(&anna_id).await.unwrap().unwrap();
    assert_eq!(stored.secret.as_bytes(), anna_secret.as_bytes());
    pass_two_factor(&running, &betty, &betty_secret).await;
    assert!(current.totp(&betty_id).await.unwrap().is_some());
    crate::accounts::drop_tables(&database).await.unwrap();
    running.shutdown().await.unwrap();
}
