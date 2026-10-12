//! 已有库的升级：`disabled` 列加入之前建出的 `fly_users` 由 `SeaOrmAccountService::migrations()` 补齐。

use super::{drop_tables, PASSWORD, TOTP_KEY};
use crate::account::NewAccount;
use crate::seaorm::account::tables::user;
use crate::seaorm::account::{PasswordParams, SeaOrmAccountService, TotpKey};
use sea_orm::sea_query::Table;
use sea_orm::{ConnectionTrait, DatabaseConnection};
use sea_orm_migration::SchemaManager;

/// 去掉 `disabled` 列得到旧版表结构，再把全部迁移执行两遍：第一遍补列，第二遍不改动，账户读写随后可用。
pub(super) async fn an_older_users_table_gains_the_disabled_column(db: &DatabaseConnection) {
    drop_tables(db).await;
    SeaOrmAccountService::create_tables(db).await.unwrap();
    let mut older = Table::alter();
    older
        .table(user::Entity)
        .drop_column(user::Column::Disabled);
    db.execute(&older).await.unwrap();
    let manager = SchemaManager::new(db);
    assert!(!manager.has_column("fly_users", "disabled").await.unwrap());

    for _ in 0..2 {
        for migration in SeaOrmAccountService::migrations() {
            migration.up(&manager).await.unwrap();
        }
        assert!(manager.has_column("fly_users", "disabled").await.unwrap());
    }
    let key = TotpKey::from_hex(TOTP_KEY).unwrap();
    let accounts = SeaOrmAccountService::new(db.clone(), key, "kxed-fly-test")
        .unwrap()
        .password_params(PasswordParams::new(8, 1, 1, None).unwrap())
        .unwrap();
    let account = NewAccount {
        username: "erin",
        display_name: "Erin",
        password: PASSWORD,
    };
    accounts.create_user(account).await.unwrap();
    let erin = accounts.show_user("erin").await.unwrap().unwrap();
    assert!(!erin.disabled);
}
