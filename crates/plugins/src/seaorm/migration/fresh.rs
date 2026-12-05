//! `migrate fresh`：不经 `down`，在迁移锁下删掉业务表再重跑全部迁移。删除范围与各后端的原子性见 `README.md`。

use super::SerializedMigration;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, DbErr, Statement};
use sea_orm_migration::{MigratorTrait, MigratorTraitSelf};

/// 框架自己建的表（Task、Cron、session、认证记录）都以它开头且表名不可配置，`fresh` 靠它认出不该删的表。
const FRAMEWORK_PREFIX: &str = "kxed_";

const POSTGRES_OBJECTS: &str = "SELECT table_name::text AS name, table_type::text AS kind FROM information_schema.tables WHERE table_schema = current_schema() AND table_type IN ('BASE TABLE', 'VIEW')";

const MYSQL_OBJECTS: &str = "SELECT CAST(table_name AS CHAR) AS name, CAST(table_type AS CHAR) AS kind FROM information_schema.tables WHERE table_schema = DATABASE() AND table_type IN ('BASE TABLE', 'VIEW')";

/// 按建表的逆序：引用别的表的表通常后建，先删它。
const SQLITE_OBJECTS: &str = "SELECT name, CASE type WHEN 'view' THEN 'VIEW' ELSE 'BASE TABLE' END AS kind FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY rowid DESC";

const POSTGRES_ENUMS: &str = "SELECT t.typname::text AS name FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace WHERE n.nspname = current_schema() AND t.typtype = 'e'";

struct Object {
    name: String,
    view: bool,
}

impl SerializedMigration {
    /// 返回重新执行的迁移名。迁移记录表随业务表一起删除，所以全部迁移都重新执行。
    pub(crate) async fn fresh<M: MigratorTrait>(self) -> Result<Vec<String>, DbErr> {
        if let Err(error) = drop_application_objects(&self.transaction).await {
            return Err(self.give_up(error).await);
        }
        self.apply::<M>(None).await
    }

    /// 运行期聚合迁移器的 `fresh`。
    pub(crate) async fn fresh_self<M: MigratorTraitSelf>(
        self,
        migrator: &M,
    ) -> Result<Vec<String>, DbErr> {
        if let Err(error) = drop_application_objects(&self.transaction).await {
            return Err(self.give_up(error).await);
        }
        self.apply_self(migrator, None).await
    }
}

async fn drop_application_objects(transaction: &DatabaseTransaction) -> Result<(), DbErr> {
    let backend = transaction.get_database_backend();
    match backend {
        DbBackend::Postgres => {
            let objects = objects(transaction, POSTGRES_OBJECTS).await?;
            drop_objects(transaction, &objects, '"', " CASCADE").await?;
            for name in names(transaction, POSTGRES_ENUMS).await? {
                let sql = format!("DROP TYPE IF EXISTS {} CASCADE", quoted('"', &name));
                transaction.execute_unprepared(&sql).await?;
            }
            Ok(())
        }
        DbBackend::MySql => {
            let objects = objects(transaction, MYSQL_OBJECTS).await?;
            // 会话变量留在连接上，删表失败也要改回来再把连接还给池。
            transaction
                .execute_unprepared("SET FOREIGN_KEY_CHECKS = 0")
                .await?;
            let dropped = drop_objects(transaction, &objects, '`', "").await;
            let restored = transaction
                .execute_unprepared("SET FOREIGN_KEY_CHECKS = 1")
                .await
                .map(drop);
            dropped.and(restored)
        }
        DbBackend::Sqlite => {
            let objects = objects(transaction, SQLITE_OBJECTS).await?;
            // 事务里改不了 `foreign_keys`；外键检查推迟到提交，那时被引用的表与引用它的表都已删除。
            transaction
                .execute_unprepared("PRAGMA defer_foreign_keys = ON")
                .await?;
            drop_objects(transaction, &objects, '"', "").await
        }
        other => Err(DbErr::BackendNotSupported {
            db: other.as_str(),
            ctx: "kxed migrate fresh",
        }),
    }
}

/// 视图先删：它依赖的表删掉后，SQLite 与 MySQL 会留下失效的视图。
async fn drop_objects(
    transaction: &DatabaseTransaction,
    objects: &[Object],
    quote: char,
    suffix: &str,
) -> Result<(), DbErr> {
    let views = objects.iter().filter(|object| object.view);
    let tables = objects.iter().filter(|object| !object.view);
    for object in views.chain(tables) {
        let kind = if object.view { "VIEW" } else { "TABLE" };
        let name = quoted(quote, &object.name);
        let sql = format!("DROP {kind} IF EXISTS {name}{suffix}");
        transaction.execute_unprepared(&sql).await?;
    }
    Ok(())
}

async fn objects(transaction: &DatabaseTransaction, sql: &str) -> Result<Vec<Object>, DbErr> {
    let statement = Statement::from_string(transaction.get_database_backend(), sql.to_owned());
    let mut objects = Vec::new();
    for row in transaction.query_all_raw(statement).await? {
        let name = row.try_get::<String>("", "name")?;
        let view = row.try_get::<String>("", "kind")? == "VIEW";
        if is_application(&name) {
            objects.push(Object { name, view });
        }
    }
    Ok(objects)
}

async fn names(transaction: &DatabaseTransaction, sql: &str) -> Result<Vec<String>, DbErr> {
    let statement = Statement::from_string(transaction.get_database_backend(), sql.to_owned());
    let mut names = Vec::new();
    for row in transaction.query_all_raw(statement).await? {
        let name = row.try_get::<String>("", "name")?;
        if is_application(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

fn is_application(name: &str) -> bool {
    !name.starts_with(FRAMEWORK_PREFIX)
}

/// 名字来自数据库目录，可以含引号字符；成对写出才不会截断标识符。
fn quoted(quote: char, name: &str) -> String {
    let doubled = format!("{quote}{quote}");
    format!("{quote}{}{quote}", name.replace(quote, doubled.as_str()))
}

#[cfg(test)]
mod tests {
    use super::{is_application, quoted};

    #[test]
    fn framework_tables_are_recognised_by_their_prefix() {
        assert!(!is_application("kxed_task_records"));
        assert!(!is_application("kxed_session_records"));
        assert!(is_application("seaql_migrations"));
        assert!(is_application("orders"));
    }

    #[test]
    fn a_quote_inside_a_name_is_doubled() {
        assert_eq!(quoted('"', "odd\"name"), "\"odd\"\"name\"");
        assert_eq!(quoted('`', "odd`name"), "`odd``name`");
    }
}
