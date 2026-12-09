//! 账户表的单条干净迁移校验：建齐五张表与全部索引、回滚删除与重跑幂等。

use super::{drop_tables, test_tables};
use crate::fly::seaorm::account::SeaOrmAccountService;
use sea_orm::DatabaseConnection;
use sea_orm_migration::SchemaManager;

pub(super) async fn migrations_roll_back_in_reverse_and_apply_again(db: &DatabaseConnection) {
    drop_tables(db).await;
    let tables = test_tables();
    let all_tables = [
        tables.users.as_str(),
        tables.tenants.as_str(),
        tables.memberships.as_str(),
        tables.login_limits.as_str(),
        tables.recovery_codes.as_str(),
    ];
    let members_index = tables.members_by_tenant_index();
    let roles_index = tables.members_by_role_index();
    let manager = SchemaManager::new(db);
    let migrations = SeaOrmAccountService::migrations(tables.clone());
    assert_eq!(
        migrations.len(),
        1,
        "account scaffold ships a single clean migration"
    );
    let schema = &migrations[0];

    for _ in 0..2 {
        schema.up(&manager).await.unwrap();
        for table in all_tables {
            assert!(manager.has_table(table).await.unwrap(), "{table}");
        }
        assert!(manager
            .has_column(&tables.users, "disabled")
            .await
            .unwrap());
        assert!(manager
            .has_column(&tables.users, "must_change_password")
            .await
            .unwrap());
        for index in [&members_index, &roles_index] {
            assert!(
                manager.has_index(&tables.memberships, index).await.unwrap(),
                "{index}"
            );
        }
    }

    for _ in 0..2 {
        schema.down(&manager).await.unwrap();
        for table in all_tables {
            assert!(!manager.has_table(table).await.unwrap(), "{table}");
        }
    }

    schema.up(&manager).await.unwrap();
    for table in all_tables {
        assert!(manager.has_table(table).await.unwrap(), "{table}");
    }
    assert!(manager
        .has_column(&tables.users, "disabled")
        .await
        .unwrap());
    assert!(manager
        .has_column(&tables.users, "must_change_password")
        .await
        .unwrap());
    for index in [&members_index, &roles_index] {
        assert!(manager.has_index(&tables.memberships, index).await.unwrap());
    }
}
