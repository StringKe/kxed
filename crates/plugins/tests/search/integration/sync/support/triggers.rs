use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_plugins::seaorm::SqlDialect;
use kxed_plugins::search::sync;

const SQLITE_TRIGGER: &str = "CREATE TRIGGER {trigger} AFTER INSERT ON {outbox} WHEN NEW.item_key = '{on}' BEGIN {action}; END";
const POSTGRES_FUNCTION: &str = "CREATE OR REPLACE FUNCTION {trigger}() RETURNS trigger AS $$ BEGIN IF NEW.item_key = '{on}' THEN {action}; END IF; RETURN NEW; END $$ LANGUAGE plpgsql";
const POSTGRES_TRIGGER: &str =
    "CREATE TRIGGER {trigger} AFTER INSERT ON {outbox} FOR EACH ROW EXECUTE FUNCTION {trigger}()";
const MYSQL_TRIGGER: &str = "CREATE TRIGGER {trigger} AFTER INSERT ON {outbox} FOR EACH ROW BEGIN IF NEW.item_key = '{on}' THEN {action}; END IF; END";
const PLANT: &str = "INSERT INTO {dead} (id, index_name, item_key, seq, reason, attempts, failed_at) VALUES (NEW.id, NEW.index_name, '{planted}', 0, 'planted during a replay', 1, 0)";

/// outbox 插入触发器动作：插入 `on` 时令语句报错，或在同一事务向死信表追加一条 `planted` 死信。
pub enum OutboxFault<'a> {
    Reject { on: &'a str },
    Plant { on: &'a str, planted: &'a str },
}

/// 通过数据库触发器注入重放中途的存储报错与并发死信写入（在 SQLite、PostgreSQL 与 MySQL 上运行）。
pub async fn install_outbox_trigger(db: &DatabaseConnection, fault: OutboxFault<'_>) {
    let dialect = kxed_plugins::seaorm::dialect(db).await.unwrap();
    let (on, action) = match fault {
        OutboxFault::Reject { on } => (on, reject(dialect).to_owned()),
        OutboxFault::Plant { on, planted } => (on, PLANT.replace("{planted}", planted)),
    };
    let templates: &[&str] = match dialect {
        SqlDialect::Sqlite => &[SQLITE_TRIGGER],
        SqlDialect::Postgres => &[POSTGRES_FUNCTION, POSTGRES_TRIGGER],
        SqlDialect::MySql => &[MYSQL_TRIGGER],
        other => panic!(
            "{other:?} has no triggers; run shared_database_sync_triggers on PostgreSQL or MySQL"
        ),
    };
    for template in templates {
        let statement = template.replace("{on}", on).replace("{action}", &action);
        db.execute_unprepared(&tables(&statement)).await.unwrap();
    }
}

pub async fn drop_outbox_trigger(db: &DatabaseConnection) {
    let statements: &[&str] = match kxed_plugins::seaorm::dialect(db).await.unwrap() {
        SqlDialect::Postgres => &[
            "DROP TRIGGER IF EXISTS {trigger} ON {outbox}",
            "DROP FUNCTION IF EXISTS {trigger}()",
        ],
        _ => &["DROP TRIGGER IF EXISTS {trigger}"],
    };
    for statement in statements {
        db.execute_unprepared(&tables(statement)).await.unwrap();
    }
}

fn reject(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::Sqlite => "SELECT RAISE(ABORT, 'scripted outbox fault')",
        SqlDialect::Postgres => "RAISE EXCEPTION 'scripted outbox fault'",
        _ => "SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'scripted outbox fault'",
    }
}

fn tables(template: &str) -> String {
    template
        .replace("{trigger}", "kxed_test_outbox_fault")
        .replace("{outbox}", sync::OUTBOX_TABLE)
        .replace("{dead}", sync::DEAD_LETTER_TABLE)
}
