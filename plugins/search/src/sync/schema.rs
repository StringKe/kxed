use super::sql::{begin, failed, DEAD_LETTER, OUTBOX, PROGRESS};
use crate::SearchError;
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_plugin_seaorm::SqlDialect;

const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";
/// TiDB 默认按实例缓存自增区间，不同实例分配的 id 与分配顺序无关；
/// outbox 的 id 是版本号，必须用 `AUTO_ID_CACHE=1` 取得全局单调。
const TIDB_OPTIONS: &str =
    " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin AUTO_ID_CACHE=1";

/// 领取按 id 序取到期行，claim 索引以 id 打头：沿索引过滤 `lease_until`、在 LIMIT 处停下，不把全部到期行取出再排序。
const OUTBOX_INDEXES: [(&str, &str); 3] = [
    ("kxed_search_outbox_claim", "id, lease_until"),
    ("kxed_search_outbox_key", "index_name, item_key, id"),
    ("kxed_search_outbox_owner", "lease_owner"),
];
const DEAD_LETTER_INDEXES: [(&str, &str); 1] =
    [("kxed_search_dead_letter_index", "index_name, id")];

/// 建立 outbox、dead letter 与导入进度三张表，可重复执行。目录里已有完整结构时不执行 DDL；
/// PostgreSQL 用带 `lock_timeout` 的事务与 advisory lock 串行化多进程同时迁移。
pub async fn migrate(db: &DatabaseConnection) -> Result<(), SearchError> {
    if current(db).await? {
        return Ok(());
    }
    let dialect = kxed_plugin_seaorm::dialect(db)
        .await
        .map_err(failed("search sync dialect detection"))?;
    if dialect == SqlDialect::Postgres {
        let transaction = begin(db).await?;
        kxed_plugin_seaorm::lock_for_ddl(&transaction, (1803052388, 1936028776))
            .await
            .map_err(failed("search sync migration lock"))?;
        create(&transaction, dialect).await?;
        transaction
            .commit()
            .await
            .map_err(failed("search sync migration"))
    } else {
        create(db, dialect).await
    }
}

async fn create(db: &impl ConnectionTrait, dialect: SqlDialect) -> Result<(), SearchError> {
    let (id, options) = match dialect {
        SqlDialect::Postgres => ("id BIGSERIAL PRIMARY KEY", ""),
        SqlDialect::Sqlite => ("id INTEGER PRIMARY KEY AUTOINCREMENT", ""),
        SqlDialect::MySql => (
            "id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY",
            MYSQL_OPTIONS,
        ),
        SqlDialect::TiDb => (
            "id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY",
            TIDB_OPTIONS,
        ),
    };
    let mysql = dialect.is_mysql_family();
    let inline = |indexes: &[(&str, &str)]| -> String {
        if !mysql {
            return String::new();
        }
        indexes
            .iter()
            .map(|(name, columns)| format!(", INDEX {name} ({columns})"))
            .collect()
    };
    let (outbox_indexes, dead_letter_indexes) = (OUTBOX_INDEXES, DEAD_LETTER_INDEXES);
    let statements = [
        format!(
            "CREATE TABLE IF NOT EXISTS {OUTBOX} ({id}, index_name VARCHAR(128) NOT NULL, \
             item_key VARCHAR(255) NOT NULL, created_at BIGINT NOT NULL, \
             lease_owner VARCHAR(96) NULL, lease_until BIGINT NOT NULL DEFAULT 0, \
             attempts INT NOT NULL DEFAULT 0, last_error VARCHAR(512) NULL{}){options}",
            inline(&outbox_indexes)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {DEAD_LETTER} ({id}, index_name VARCHAR(128) NOT NULL, \
             item_key VARCHAR(255) NOT NULL, seq BIGINT NOT NULL, reason VARCHAR(512) NOT NULL, \
             attempts INT NOT NULL, failed_at BIGINT NOT NULL{}){options}",
            inline(&dead_letter_indexes)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {PROGRESS} (target_index VARCHAR(160) NOT NULL PRIMARY KEY, \
             index_name VARCHAR(128) NOT NULL, last_key VARCHAR(255) NULL, \
             started_seq BIGINT NOT NULL, rows_done BIGINT NOT NULL, state VARCHAR(16) NOT NULL, \
             updated_at BIGINT NOT NULL, previous_index VARCHAR(160) NULL){options}"
        ),
    ];
    for statement in statements {
        db.execute_unprepared(&statement)
            .await
            .map_err(failed("search sync migration"))?;
    }
    add_previous_column(db, dialect).await?;
    if mysql {
        return Ok(());
    }
    let separate = outbox_indexes
        .iter()
        .map(|index| (OUTBOX, index))
        .chain(dead_letter_indexes.iter().map(|index| (DEAD_LETTER, index)));
    for (table, (name, columns)) in separate {
        db.execute_unprepared(&format!(
            "CREATE INDEX IF NOT EXISTS {name} ON {table} ({columns})"
        ))
        .await
        .map_err(failed("search sync migration"))?;
    }
    Ok(())
}

/// `ADD COLUMN IF NOT EXISTS` 与建索引一样无事可做也先拿表锁，`previous_index` 因此也在探测列里。
async fn current(db: &DatabaseConnection) -> Result<bool, SearchError> {
    let probes = [
        format!(
            "SELECT id, index_name, item_key, created_at, lease_owner, lease_until, attempts, \
             last_error FROM {OUTBOX} WHERE 1 = 0"
        ),
        format!(
            "SELECT id, index_name, item_key, seq, reason, attempts, failed_at \
             FROM {DEAD_LETTER} WHERE 1 = 0"
        ),
        format!(
            "SELECT target_index, index_name, last_key, started_seq, rows_done, state, updated_at, \
             previous_index FROM {PROGRESS} WHERE 1 = 0"
        ),
    ];
    let indexes: Vec<&str> = OUTBOX_INDEXES
        .iter()
        .chain(&DEAD_LETTER_INDEXES)
        .map(|(name, _)| *name)
        .collect();
    kxed_plugin_seaorm::schema_current(db, &probes, &indexes)
        .await
        .map_err(failed("search sync migration check"))
}

/// 已有进度表可能缺少 `previous_index`。MySQL 不支持 `ADD COLUMN IF NOT EXISTS`，先探测列；
/// 多进程同时补列时后到者的 ALTER 失败，再探测一次确认列已存在即可。
async fn add_previous_column(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
) -> Result<(), SearchError> {
    let alter = format!("ALTER TABLE {PROGRESS} ADD COLUMN previous_index VARCHAR(160) NULL");
    if dialect == SqlDialect::Postgres {
        return db
            .execute_unprepared(&alter.replace("ADD COLUMN", "ADD COLUMN IF NOT EXISTS"))
            .await
            .map(drop)
            .map_err(failed("search sync migration"));
    }
    let probe = format!("SELECT previous_index FROM {PROGRESS} WHERE 1 = 0");
    if db.execute_unprepared(&probe).await.is_ok() {
        return Ok(());
    }
    match db.execute_unprepared(&alter).await {
        Ok(_) => Ok(()),
        Err(_) if db.execute_unprepared(&probe).await.is_ok() => Ok(()),
        Err(error) => Err(failed("search sync migration")(error)),
    }
}
