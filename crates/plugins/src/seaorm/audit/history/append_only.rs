//! 审计日志表只允许 INSERT：UPDATE 与 DELETE（PostgreSQL 另有 TRUNCATE）由触发器报错，整条语句随之失败。
//! 触发器与函数名均随 [`AuditTables`] 派生。TiDB 没有触发器，安装时返回错误，不静默放过。

use super::AuditTables;
use kxed_core::audit::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr};

/// 使用默认表名先删同名触发器再建。
#[cfg(test)]
pub(crate) async fn create(db: &impl ConnectionTrait, dialect: SqlDialect) -> Result<(), DbErr> {
    create_with(db, dialect, &AuditTables::default()).await
}

/// 使用指定 [`AuditTables`] 先删同名触发器再建，迁移重跑与测试建表都得到同一组触发器。
pub async fn create_with(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    tables.validate()?;
    drop_triggers_with(db, dialect, tables).await?;
    for statement in statements(dialect, tables)? {
        db.execute_unprepared(&statement).await?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) async fn drop_triggers(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
) -> Result<(), DbErr> {
    drop_triggers_with(db, dialect, &AuditTables::default()).await
}

pub async fn drop_triggers_with(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuditTables,
) -> Result<(), DbErr> {
    tables.validate()?;
    let table = &tables.audit_log;
    let no_update = tables.no_update_trigger();
    let no_delete = tables.no_delete_trigger();
    let no_truncate = tables.no_truncate_trigger();
    let reject_fn = tables.reject_function();
    let mut statements = Vec::new();
    match dialect {
        SqlDialect::Postgres => {
            for trigger in [&no_update, &no_delete, &no_truncate] {
                statements.push(format!("DROP TRIGGER IF EXISTS {trigger} ON {table}"));
            }
            statements.push(format!("DROP FUNCTION IF EXISTS {reject_fn}()"));
        }
        SqlDialect::TiDb => return Err(unsupported(table)),
        SqlDialect::MySql | SqlDialect::Sqlite => {
            for trigger in [&no_update, &no_delete] {
                statements.push(format!("DROP TRIGGER IF EXISTS {trigger}"));
            }
        }
    }
    for statement in statements {
        db.execute_unprepared(&statement).await?;
    }
    Ok(())
}

fn statements(dialect: SqlDialect, tables: &AuditTables) -> Result<Vec<String>, DbErr> {
    let table = &tables.audit_log;
    let no_update = tables.no_update_trigger();
    let no_delete = tables.no_delete_trigger();
    let no_truncate = tables.no_truncate_trigger();
    let reject_fn = tables.reject_function();
    let message = tables.append_only_message();
    let row = |trigger: &str, event: &str, body: &str| {
        format!("CREATE TRIGGER {trigger} BEFORE {event} ON {table} FOR EACH ROW {body}")
    };
    Ok(match dialect {
        SqlDialect::Postgres => {
            let execute = format!("EXECUTE FUNCTION {reject_fn}()");
            vec![
                format!(
                    "CREATE FUNCTION {reject_fn}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION '{message}'; END $$"
                ),
                row(&no_update, "UPDATE", &execute),
                row(&no_delete, "DELETE", &execute),
                format!(
                    "CREATE TRIGGER {no_truncate} BEFORE TRUNCATE ON {table} FOR EACH STATEMENT {execute}"
                ),
            ]
        }
        SqlDialect::MySql => {
            let signal = format!("SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = '{message}'");
            vec![
                row(&no_update, "UPDATE", &signal),
                row(&no_delete, "DELETE", &signal),
            ]
        }
        SqlDialect::Sqlite => {
            let raise = format!("BEGIN SELECT RAISE(ABORT, '{message}'); END");
            vec![
                row(&no_update, "UPDATE", &raise),
                row(&no_delete, "DELETE", &raise),
            ]
        }
        SqlDialect::TiDb => return Err(unsupported(table)),
    })
}

fn unsupported(table: &str) -> DbErr {
    DbErr::Custom(format!(
        "audit::append_only_migrations needs triggers, which TiDB does not support; revoke UPDATE and DELETE on {table} from the application user instead"
    ))
}
