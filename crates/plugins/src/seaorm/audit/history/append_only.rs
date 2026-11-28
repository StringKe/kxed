//! `kxed_audit_log` 只允许 INSERT：UPDATE 与 DELETE（PostgreSQL 另有 TRUNCATE）由触发器报错，整条语句随之失败。
//! 建表之后由迁移安装，测试建表共用。TiDB 没有触发器，安装时返回错误，不静默放过。

use kxed_core::audit::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr};

const NO_UPDATE: &str = "kxed_audit_log_no_update";
const NO_DELETE: &str = "kxed_audit_log_no_delete";
const NO_TRUNCATE: &str = "kxed_audit_log_no_truncate";
const REJECT_FUNCTION: &str = "kxed_audit_log_reject";
const MESSAGE: &str = "kxed_audit_log is append-only";

/// 先删同名触发器再建，迁移重跑与测试建表都得到同一组触发器。
pub(crate) async fn create(db: &impl ConnectionTrait, dialect: SqlDialect) -> Result<(), DbErr> {
    drop_triggers(db, dialect).await?;
    for statement in statements(dialect)? {
        db.execute_unprepared(&statement).await?;
    }
    Ok(())
}

pub(crate) async fn drop_triggers(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
) -> Result<(), DbErr> {
    let mut statements = Vec::new();
    match dialect {
        SqlDialect::Postgres => {
            for trigger in [NO_UPDATE, NO_DELETE, NO_TRUNCATE] {
                statements.push(format!(
                    "DROP TRIGGER IF EXISTS {trigger} ON kxed_audit_log"
                ));
            }
            statements.push(format!("DROP FUNCTION IF EXISTS {REJECT_FUNCTION}()"));
        }
        SqlDialect::TiDb => return Err(unsupported()),
        SqlDialect::MySql | SqlDialect::Sqlite => {
            for trigger in [NO_UPDATE, NO_DELETE] {
                statements.push(format!("DROP TRIGGER IF EXISTS {trigger}"));
            }
        }
    }
    for statement in statements {
        db.execute_unprepared(&statement).await?;
    }
    Ok(())
}

fn statements(dialect: SqlDialect) -> Result<Vec<String>, DbErr> {
    let row = |trigger: &str, event: &str, body: &str| {
        format!("CREATE TRIGGER {trigger} BEFORE {event} ON kxed_audit_log FOR EACH ROW {body}")
    };
    Ok(match dialect {
        SqlDialect::Postgres => {
            let execute = format!("EXECUTE FUNCTION {REJECT_FUNCTION}()");
            vec![
                format!("CREATE FUNCTION {REJECT_FUNCTION}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION '{MESSAGE}'; END $$"),
                row(NO_UPDATE, "UPDATE", &execute),
                row(NO_DELETE, "DELETE", &execute),
                format!("CREATE TRIGGER {NO_TRUNCATE} BEFORE TRUNCATE ON kxed_audit_log FOR EACH STATEMENT {execute}"),
            ]
        }
        SqlDialect::MySql => {
            let signal = format!("SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = '{MESSAGE}'");
            vec![
                row(NO_UPDATE, "UPDATE", &signal),
                row(NO_DELETE, "DELETE", &signal),
            ]
        }
        SqlDialect::Sqlite => {
            let raise = format!("BEGIN SELECT RAISE(ABORT, '{MESSAGE}'); END");
            vec![
                row(NO_UPDATE, "UPDATE", &raise),
                row(NO_DELETE, "DELETE", &raise),
            ]
        }
        SqlDialect::TiDb => return Err(unsupported()),
    })
}

fn unsupported() -> DbErr {
    DbErr::Custom("audit::append_only_migrations needs triggers, which TiDB does not support; revoke UPDATE and DELETE on kxed_audit_log from the application user instead".to_owned())
}
