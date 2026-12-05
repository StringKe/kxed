use super::indexes::{AccountIndexes, AccountLookupIndexes};
use super::tables::user;
use super::username::normalized;
use super::SeaOrmAccountService;
use sea_orm::sea_query::{ColumnDef, Expr, Table};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbBackend, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Statement, TryGetable,
};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

impl SeaOrmAccountService {
    /// 账户存储五张表的迁移序列：建表、`disabled` 列、用户名规整与两批查询索引各占一条，应用并入自身 `Migrator::migrations()` 后与业务表共用同一把迁移锁执行。
    /// `migrate down` 依次删除索引、跳过不可逆的用户名规整、删除 `disabled` 列，最后删除五张表及其中数据。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(AccountTables),
            Box::new(UserDisabledColumn),
            Box::new(NormalizedUsernames),
            Box::new(AccountIndexes),
            Box::new(AccountLookupIndexes),
            Box::new(UserMustChangePasswordColumn),
        ]
    }
}

struct AccountTables;

impl MigrationName for AccountTables {
    fn name(&self) -> &str {
        "m20261011_000001_fly_account_tables"
    }
}

#[async_trait]
impl MigrationTrait for AccountTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        SeaOrmAccountService::create_tables(manager.get_connection()).await
    }

    /// 账户、租户、成员关系与恢复码随表一起删除，只在这些数据可以丢弃的库上回滚。
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        SeaOrmAccountService::drop_tables(manager.get_connection()).await
    }
}

/// 为尚无 `disabled` 列的 `fly_users` 表补齐该列；列已存在时跳过。
struct UserDisabledColumn;

impl MigrationName for UserDisabledColumn {
    fn name(&self) -> &str {
        "m20261012_000001_fly_users_disabled"
    }
}

#[async_trait]
impl MigrationTrait for UserDisabledColumn {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.has_column("fly_users", "disabled").await? {
            return Ok(());
        }
        let mut disabled = ColumnDef::new(user::Column::Disabled);
        disabled.boolean().not_null().default(false);
        let mut alter = Table::alter();
        alter.table(user::Entity).add_column(disabled);
        manager.alter_table(alter).await
    }

    /// 实体读写都带 `disabled` 列：回滚到这一步之后账户读写不可用，直到再 `up` 或继续回滚建表迁移。
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !manager.has_column("fly_users", "disabled").await? {
            return Ok(());
        }
        let mut alter = Table::alter();
        alter
            .table(user::Entity)
            .drop_column(user::Column::Disabled);
        manager.alter_table(alter).await
    }
}

/// 为尚无 `must_change_password` 列的 `fly_users` 表补齐该列；列已存在时跳过。
struct UserMustChangePasswordColumn;

impl MigrationName for UserMustChangePasswordColumn {
    fn name(&self) -> &str {
        "m20261205_000001_fly_users_must_change_password"
    }
}

#[async_trait]
impl MigrationTrait for UserMustChangePasswordColumn {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.has_column("fly_users", "must_change_password").await? {
            return Ok(());
        }
        let mut col = ColumnDef::new(user::Column::MustChangePassword);
        col.boolean().not_null().default(false);
        let mut alter = Table::alter();
        alter.table(user::Entity).add_column(col);
        manager.alter_table(alter).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !manager.has_column("fly_users", "must_change_password").await? {
            return Ok(());
        }
        let mut alter = Table::alter();
        alter
            .table(user::Entity)
            .drop_column(user::Column::MustChangePassword);
        manager.alter_table(alter).await
    }
}

/// 将 MySQL 与 TiDB 的 `fly_users` 转为 `utf8mb4_bin`，并将存量用户名改写为规整形式。
struct NormalizedUsernames;

impl MigrationName for NormalizedUsernames {
    fn name(&self) -> &str {
        "m20261015_000001_fly_usernames"
    }
}

#[async_trait]
impl MigrationTrait for NormalizedUsernames {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        binary_usernames(db).await?;
        normalize_rows(db).await
    }

    /// 用户名规整不可逆，回滚不改动已存的用户名与排序规则。
    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

async fn scalar<T: TryGetable, C: ConnectionTrait>(db: &C, sql: &str) -> Result<Option<T>, DbErr> {
    let statement = Statement::from_string(db.get_database_backend(), sql);
    match db.query_one_raw(statement).await? {
        Some(row) => Ok(Some(row.try_get_by_index::<T>(0)?)),
        None => Ok(None),
    }
}

/// 已有的表在服务器缺省排序规则（MySQL 8 是 `utf8mb4_0900_ai_ci`）下建出时就地转换。迁移锁已串行同时启动的进程；
/// MySQL 上转换前把 `lock_wait_timeout` 设成 5 秒，业务事务持有表的元数据锁时迁移失败而不是让此后的写入排在 DDL 后面。
async fn binary_usernames<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    if db.get_database_backend() != DbBackend::MySql {
        return Ok(());
    }
    let binary = "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema = DATABASE() \
                  AND table_name = 'fly_users' AND column_name = 'username' AND collation_name = 'utf8mb4_bin'";
    if scalar::<i64, _>(db, binary).await? == Some(1) {
        return Ok(());
    }
    let version = scalar::<String, _>(db, "SELECT VERSION()").await?;
    let mysql = !version.unwrap_or_default().contains("TiDB");
    if mysql {
        db.execute_unprepared("SET SESSION lock_wait_timeout = 5")
            .await?;
    }
    let converted = db
        .execute_unprepared(
            "ALTER TABLE fly_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_bin",
        )
        .await
        .map(drop);
    if !mysql {
        return converted;
    }
    let restored = db
        .execute_unprepared("SET SESSION lock_wait_timeout = DEFAULT")
        .await
        .map(drop);
    converted.and(restored)
}

const PAGE: u64 = 500;

async fn page<C: ConnectionTrait>(db: &C, after: i64) -> Result<Vec<(i64, String)>, DbErr> {
    user::Entity::find()
        .select_only()
        .columns([user::Column::Id, user::Column::Username])
        .filter(user::Column::Id.gt(after))
        .order_by_asc(user::Column::Id)
        .limit(PAGE)
        .into_tuple()
        .all(db)
        .await
}

fn fingerprint(folded: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    folded.hash(&mut hasher);
    hasher.finish()
}

/// 第一遍的冲突表：每行只留规整名的 64 位指纹与 id（约 16 字节）。指纹相同而规整名不同的行都留在同一个桶里，后来的行逐个回表核对桶里的每一行，指纹碰撞不会挡住之后真正的重名。
#[derive(Default)]
struct Seen(HashMap<u64, Vec<i64>>);

impl Seen {
    /// 桶里有规整名相同的行时返回它的 id 与原写法，否则登记这一行；`original` 按 id 回表取原写法。
    async fn admit<F, Fut>(
        &mut self,
        key: u64,
        id: i64,
        folded: &str,
        mut original: F,
    ) -> Result<Option<(i64, String)>, DbErr>
    where
        F: FnMut(i64) -> Fut,
        Fut: std::future::Future<Output = Result<String, DbErr>>,
    {
        let bucket = self.0.entry(key).or_default();
        for &other in bucket.iter() {
            let name = original(other).await?;
            if normalized(&name) == folded {
                return Ok(Some((other, name)));
            }
        }
        bucket.push(id);
        Ok(None)
    }
}

async fn username_of<C: ConnectionTrait>(db: &C, id: i64) -> Result<String, DbErr> {
    let found = user::Entity::find_by_id(id)
        .select_only()
        .column(user::Column::Username)
        .into_tuple::<String>()
        .one(db)
        .await?;
    Ok(found.unwrap_or_default())
}

/// 两遍分页：第一遍查冲突，第二遍逐页改写。两行用户名规整后相同时（例如 PostgreSQL 上的 `Alice` 与 `alice`），在改写任何一行前失败，报错写出两行的 id 与原写法，运维按 id 删掉或改名其中一行后重跑。
async fn normalize_rows<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    let mut seen = Seen::default();
    let mut after = i64::MIN;
    loop {
        let rows = page(db, after).await?;
        let Some(&(last, _)) = rows.last() else {
            break;
        };
        for (id, username) in rows {
            let folded = normalized(&username);
            let key = fingerprint(&folded);
            let found = seen.admit(key, id, &folded, |other| username_of(db, other));
            if let Some((other, original)) = found.await? {
                let message = collision(other, &original, id, &username, &folded);
                return Err(DbErr::Custom(message));
            }
        }
        after = last;
    }
    drop(seen);
    let mut after = i64::MIN;
    loop {
        let rows = page(db, after).await?;
        let Some(&(last, _)) = rows.last() else {
            break;
        };
        for (id, username) in rows {
            let folded = normalized(&username);
            if folded != username {
                user::Entity::update_many()
                    .col_expr(user::Column::Username, Expr::val(folded))
                    .filter(user::Column::Id.eq(id))
                    .exec(db)
                    .await?;
            }
        }
        after = last;
    }
    Ok(())
}

fn collision(first: i64, first_name: &str, second: i64, second_name: &str, folded: &str) -> String {
    format!(
        "fly_users id {first} {first_name:?} and id {second} {second_name:?} both normalize to {folded:?}; \
         keep one of them: delete the other with `fly user delete --id <ID>`, or rename it with \
         UPDATE fly_users SET username = '<new name>' WHERE id = <ID>, then run the migration again"
    )
}

#[cfg(test)]
mod tests {
    use super::{normalized, Seen};
    use std::collections::HashMap;

    /// 让三行的指纹全部相同：`bob` 与 `alice` 只是指纹碰撞，第三行 `Alice` 仍要与第二行 `alice` 比出重名。
    #[tokio::test]
    async fn a_fingerprint_collision_does_not_hide_a_later_duplicate() {
        let rows = [(1, "bob"), (2, "alice"), (3, "Alice")];
        let names: HashMap<i64, &str> = rows.into_iter().collect();
        let mut seen = Seen::default();
        let mut found = Vec::new();
        for (id, username) in rows {
            let folded = normalized(username);
            let original = |other: i64| std::future::ready(Ok(names[&other].to_owned()));
            found.push(seen.admit(0, id, &folded, original).await.unwrap());
        }
        assert_eq!(found, [None, None, Some((2, "alice".to_owned()))]);
    }
}
