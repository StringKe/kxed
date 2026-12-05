//! 存量账户表的增量迁移校验：补齐缺失的 `disabled` 列、规整存量用户名，并验证逆序回滚与重跑幂等。

use super::sealer::TestSealer;
use super::{drop_tables, PASSWORD, TOTP_KEY};
use crate::fly::account::NewAccount;
use crate::fly::seaorm::account::tables::user;
use crate::fly::seaorm::account::{PasswordParams, SeaOrmAccountService};
use sea_orm::sea_query::Table;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, EntityTrait, Set, Statement, TransactionTrait,
    TryGetable,
};
use sea_orm_migration::{MigrationTrait, SchemaManager};

/// 删掉 `disabled` 列构造缺列基线，再把全部迁移执行两遍：第一遍补列，第二遍幂等跳过，账户读写随后可用。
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
    let key = TestSealer::from_hex(TOTP_KEY);
    let accounts = SeaOrmAccountService::new(db.clone(), key, "kxed-fly-test")
        .await
        .unwrap()
        .with_password_params(PasswordParams::new(8, 1, 1, None).unwrap());
    let account = NewAccount {
        username: "erin",
        display_name: "Erin",
        password: PASSWORD,
    };
    accounts.create_user(account).await.unwrap();
    let erin = accounts.find_by_username("erin").await.unwrap().unwrap();
    assert!(!erin.disabled);
}

const TABLES: [&str; 5] = [
    "fly_users",
    "fly_tenants",
    "fly_memberships",
    "fly_login_limits",
    "fly_recovery_codes",
];

/// 迁移按逆序回滚：先删 `must_change_password` 列与两批索引，用户名规整不可逆、回滚不改动，再删 `disabled` 列，最后删五张表；重跑删索引与删表不报错，再 `up` 之后都回来。
pub(super) async fn migrations_roll_back_in_reverse_and_apply_again(db: &DatabaseConnection) {
    drop_tables(db).await;
    let manager = SchemaManager::new(db);
    let migrations = SeaOrmAccountService::migrations();
    let [tables, disabled, normalized, indexes, lookups, must_change_password] =
        migrations.as_slice()
    else {
        panic!("the account service ships six migrations");
    };
    tables.up(&manager).await.unwrap();
    disabled.up(&manager).await.unwrap();
    normalized.up(&manager).await.unwrap();
    for _ in 0..2 {
        indexes.up(&manager).await.unwrap();
        lookups.up(&manager).await.unwrap();
        for index in [MEMBERS_INDEX, ROLES_INDEX] {
            assert!(manager.has_index("fly_memberships", index).await.unwrap());
        }
    }
    must_change_password.up(&manager).await.unwrap();
    assert!(manager
        .has_column("fly_users", "must_change_password")
        .await
        .unwrap());

    must_change_password.down(&manager).await.unwrap();
    assert!(!manager
        .has_column("fly_users", "must_change_password")
        .await
        .unwrap());
    for _ in 0..2 {
        lookups.down(&manager).await.unwrap();
        indexes.down(&manager).await.unwrap();
        for index in [MEMBERS_INDEX, ROLES_INDEX] {
            assert!(!manager.has_index("fly_memberships", index).await.unwrap());
        }
    }
    normalized.down(&manager).await.unwrap();
    assert!(manager.has_column("fly_users", "disabled").await.unwrap());
    disabled.down(&manager).await.unwrap();
    assert!(manager.has_table("fly_users").await.unwrap());
    assert!(!manager.has_column("fly_users", "disabled").await.unwrap());
    for _ in 0..2 {
        tables.down(&manager).await.unwrap();
        for table in TABLES {
            assert!(!manager.has_table(table).await.unwrap(), "{table}");
        }
    }

    tables.up(&manager).await.unwrap();
    disabled.up(&manager).await.unwrap();
    normalized.up(&manager).await.unwrap();
    indexes.up(&manager).await.unwrap();
    lookups.up(&manager).await.unwrap();
    must_change_password.up(&manager).await.unwrap();
    for table in TABLES {
        assert!(manager.has_table(table).await.unwrap(), "{table}");
    }
    assert!(manager.has_column("fly_users", "disabled").await.unwrap());
    assert!(manager
        .has_column("fly_users", "must_change_password")
        .await
        .unwrap());
    for index in [MEMBERS_INDEX, ROLES_INDEX] {
        assert!(manager.has_index("fly_memberships", index).await.unwrap());
    }
}

const MEMBERS_INDEX: &str = "idx_fly_memberships_tenant_user";
const ROLES_INDEX: &str = "idx_fly_memberships_tenant_role";

/// 绕过 service 直接写入未规整的原始用户名。
async fn older_row(db: &DatabaseConnection, username: &str) -> i64 {
    let row = user::ActiveModel {
        username: Set(username.to_owned()),
        display_name: Set(username.trim().to_owned()),
        password_hash: Set("unused".to_owned()),
        stamp: Set("older".to_owned()),
        disabled: Set(false),
        challenge_failures: Set(0),
        challenge_window: Set(0),
        totp_secret: Set(None),
        totp_pending: Set(None),
        totp_pending_expires: Set(0),
        totp_last_step: Set(0),
        ..Default::default()
    };
    user::Entity::insert(row)
        .exec(db)
        .await
        .unwrap()
        .last_insert_id
}

/// 业务事务持有表的元数据锁时，转换按 `lock_wait_timeout` 5 秒后失败，不让此后的写入排在 DDL 后面；写者结束后转换照常完成。
/// 迁移与 kxed 的迁移锁一样跑在一个事务里，会话设置与 ALTER 落在同一条连接上。
async fn a_writer_holding_the_table_fails_the_conversion(
    db: &DatabaseConnection,
    normalize: &dyn MigrationTrait,
) {
    let writer = db.begin().await.unwrap();
    writer
        .execute_unprepared("UPDATE fly_users SET username = username WHERE 1 = 0")
        .await
        .unwrap();
    let migration = db.begin().await.unwrap();
    let blocked = normalize.up(&SchemaManager::new(&migration)).await;
    assert!(blocked.is_err(), "{blocked:?}");
    migration.rollback().await.unwrap();
    writer.rollback().await.unwrap();
}

async fn scalar<T: TryGetable>(db: &DatabaseConnection, sql: &str) -> T {
    let statement = Statement::from_string(db.get_database_backend(), sql);
    let row = db.query_one_raw(statement).await.unwrap().unwrap();
    row.try_get_by_index::<T>(0).unwrap()
}

/// 未规整的存量用户名由迁移改写后可按任意变体查询。MySQL 上不区分大小写排序规则的表先转成 `utf8mb4_bin`，写事务占表时转换在 5 秒后失败；
/// 其余后端上两行用户名规整后相同时迁移在改写前失败并写出两行 id 与原始值，按 id 删掉其中一行后重跑成功。
pub(super) async fn older_usernames_are_normalized(db: &DatabaseConnection) {
    drop_tables(db).await;
    let manager = SchemaManager::new(db);
    let migrations = SeaOrmAccountService::migrations();
    for migration in &migrations {
        migration.up(&manager).await.unwrap();
    }
    let normalize = &migrations[2];
    let mysql = db.get_database_backend() == DbBackend::MySql
        && !scalar::<String>(db, "SELECT VERSION()")
            .await
            .contains("TiDB");
    if mysql {
        let older =
            "ALTER TABLE fly_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci";
        db.execute_unprepared(older).await.unwrap();
        a_writer_holding_the_table_fails_the_conversion(db, &**normalize).await;
    }
    let key = TestSealer::from_hex(TOTP_KEY);
    let accounts = SeaOrmAccountService::new(db.clone(), key, "kxed-fly-test")
        .await
        .unwrap();
    let erin = older_row(db, " \u{ff25}rin").await;
    if !mysql {
        let frank = older_row(db, "Frank").await;
        let lower = older_row(db, "frank").await;
        let error = normalize.up(&manager).await.unwrap_err().to_string();
        for part in [
            format!("id {frank} \"Frank\""),
            format!("id {lower} \"frank\""),
            "fly user delete --id".to_owned(),
        ] {
            assert!(error.contains(&part), "{part}: {error}");
        }
        // 按用户名定位到的是规整形式的那一行，未规整行按 id 选中。
        assert_eq!(accounts.find_user_id("Frank").await.unwrap(), Some(lower));
        let shown = accounts.find_by_id(frank).await.unwrap().unwrap();
        assert_eq!(shown.username, "Frank");
        accounts.delete_user(frank).await.unwrap();
    }
    for _ in 0..2 {
        normalize.up(&manager).await.unwrap();
    }
    if mysql {
        let binary = "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema = DATABASE() \
                      AND table_name = 'fly_users' AND column_name = 'username' AND collation_name = 'utf8mb4_bin'";
        assert_eq!(scalar::<i64>(db, binary).await, 1);
    }
    assert_eq!(accounts.find_user_id("ERIN").await.unwrap(), Some(erin));
    let shown = accounts.find_by_username("erin").await.unwrap().unwrap();
    assert_eq!(shown.username, "erin");
}
