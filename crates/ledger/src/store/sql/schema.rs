//! SQL 账本存储幂等建表脚本，兼容 SQLite、PostgreSQL、MySQL 与 TiDB，并为全部表、列与索引提供简体中文注释。

use kxed_plugins::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, TransactionTrait,
};
use kxed_plugins::seaorm::{
    SqlDialect, dialect as detect_dialect, lock_for_ddl_named, schema_current,
};

use super::super::error::StoreError;
use super::codec::map_db_err;
use super::tables::LedgerTables;

const GROUPS_TABLE_COMMENT: &str = "复式账本分片元信息与 Fencing 租约表";
const ACCOUNTS_TABLE_COMMENT: &str = "复式账本账户当前快照表";
const EVENTS_TABLE_COMMENT: &str = "复式账本不可变批提交事件日志表";
const TRANSFERS_TABLE_COMMENT: &str = "复式账本转账流水与预留退款状态表";
const TOMBSTONES_TABLE_COMMENT: &str = "复式账本防悬挂空回滚墓碑表";
const EVENTS_GROUP_SEQ_INDEX_COMMENT: &str = "按分片与提交序号顺序扫描账本事件流";

/// 幂等创建账本所需的 5 张核心表与索引；PostgreSQL 下通过 advisory lock 串行化 DDL。
pub(super) async fn ensure_schema(
    database: &DatabaseConnection,
    tables: &LedgerTables,
) -> Result<(), StoreError> {
    tables
        .validate()
        .map_err(|err| StoreError::Unavailable(err.to_string()))?;
    let groups = &tables.groups;
    let accounts = &tables.accounts;
    let events = &tables.events;
    let transfers = &tables.transfers;
    let tombstones = &tables.tombstones;
    let probes = [
        format!(
            "SELECT group_id, fence, commit_seq, snapshot_seq, snapshot_blob, updated_at_ms FROM {groups} WHERE 1 = 0"
        ),
        format!(
            "SELECT group_id, account_id, ledger, code, flags, payload FROM {accounts} WHERE 1 = 0"
        ),
        format!(
            "SELECT group_id, commit_seq, fence, timestamp_ms, payload FROM {events} WHERE 1 = 0"
        ),
        format!(
            "SELECT group_id, transfer_id, commit_seq, effective_amount, status, pending_state, expires_at_ms, voided, refunded_amount, payload FROM {transfers} WHERE 1 = 0"
        ),
        format!(
            "SELECT group_id, target_transfer_id, void_transfer_id, timestamp_ms FROM {tombstones} WHERE 1 = 0"
        ),
    ];
    let index_name = tables.events_group_seq_index();
    let indexes = [index_name.as_str()];
    if schema_current(database, &probes, &indexes)
        .await
        .map_err(map_db_err)?
    {
        return Ok(());
    }

    let dialect = detect_dialect(database).await.map_err(map_db_err)?;
    if database.get_database_backend() != DbBackend::Postgres {
        return create_tables(database, dialect, tables)
            .await
            .map_err(map_db_err);
    }

    let txn = database.begin().await.map_err(map_db_err)?;
    let lock_name = format!("ledger:{groups}");
    lock_for_ddl_named(&txn, &lock_name)
        .await
        .map_err(map_db_err)?;
    create_tables(&txn, dialect, tables)
        .await
        .map_err(map_db_err)?;
    txn.commit().await.map_err(map_db_err)
}

pub(super) async fn create_tables(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &LedgerTables,
) -> Result<(), DbErr> {
    for sql in create_statements(dialect, tables) {
        conn.execute_unprepared(&sql).await?;
    }
    Ok(())
}

/// 生成按方言裁剪的 5 张账本表与索引 DDL；MySQL / TiDB 附带建表选项、内联索引及完整简体中文注释。
pub(crate) fn create_statements(dialect: SqlDialect, tables: &LedgerTables) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let blob = match dialect {
        SqlDialect::Postgres => "BYTEA",
        SqlDialect::MySql | SqlDialect::TiDb => "LONGBLOB",
        SqlDialect::Sqlite => "BLOB",
    };
    let options = dialect.table_options();
    let groups = &tables.groups;
    let accounts = &tables.accounts;
    let events = &tables.events;
    let transfers = &tables.transfers;
    let tombstones = &tables.tombstones;
    let events_idx = tables.events_group_seq_index();

    let groups_cols = render_columns(
        dialect,
        &[
            (
                "group_id",
                "VARCHAR(128) NOT NULL PRIMARY KEY".to_owned(),
                "账本分片唯一标识",
            ),
            (
                "fence",
                "BIGINT NOT NULL".to_owned(),
                "分片归属单调递增 Fencing 代际号",
            ),
            (
                "commit_seq",
                "BIGINT NOT NULL".to_owned(),
                "分片最新已确认提交序号",
            ),
            (
                "snapshot_seq",
                "BIGINT NOT NULL".to_owned(),
                "最新检查点快照覆盖的提交序号",
            ),
            (
                "snapshot_blob",
                format!("{blob} NULL"),
                "Postcard 编码的分片检查点快照载荷",
            ),
            (
                "updated_at_ms",
                "BIGINT NOT NULL".to_owned(),
                "分片元信息最后更新时间戳（Unix 毫秒）",
            ),
        ],
    );
    let accounts_cols = render_columns(
        dialect,
        &[
            (
                "group_id",
                "VARCHAR(128) NOT NULL".to_owned(),
                "所属账本分片标识",
            ),
            (
                "account_id",
                "VARCHAR(32) NOT NULL".to_owned(),
                "账户 128 位编号（32 位小写十六进制）",
            ),
            (
                "ledger",
                "BIGINT NOT NULL".to_owned(),
                "资产域或币种分类编号",
            ),
            ("code", "INTEGER NOT NULL".to_owned(), "业务账户科目编码"),
            ("flags", "BIGINT NOT NULL".to_owned(), "账户约束位标志"),
            (
                "payload",
                format!("{blob} NOT NULL"),
                "Postcard 编码的账户完整余额与元数据载荷",
            ),
        ],
    );
    let events_cols = render_columns(
        dialect,
        &[
            (
                "group_id",
                "VARCHAR(128) NOT NULL".to_owned(),
                "所属账本分片标识",
            ),
            (
                "commit_seq",
                "BIGINT NOT NULL".to_owned(),
                "分片内严格单调递增提交序号",
            ),
            (
                "fence",
                "BIGINT NOT NULL".to_owned(),
                "写入该批次时持有的 Fencing 代际号",
            ),
            (
                "timestamp_ms",
                "BIGINT NOT NULL".to_owned(),
                "批次提交时间戳（Unix 毫秒）",
            ),
            (
                "payload",
                format!("{blob} NOT NULL"),
                "Postcard 编码的已提交批次明细载荷",
            ),
        ],
    );
    let transfers_cols = render_columns(
        dialect,
        &[
            (
                "group_id",
                "VARCHAR(128) NOT NULL".to_owned(),
                "所属账本分片标识",
            ),
            (
                "transfer_id",
                "VARCHAR(32) NOT NULL".to_owned(),
                "转账 128 位编号（32 位小写十六进制）",
            ),
            (
                "commit_seq",
                "BIGINT NOT NULL".to_owned(),
                "落盘该流水的分片提交序号",
            ),
            (
                "effective_amount",
                "VARCHAR(32) NOT NULL".to_owned(),
                "实际生效金额（32 位小写十六进制）",
            ),
            (
                "status",
                "SMALLINT NOT NULL".to_owned(),
                "转账终态编码（0入账 1预留 2核销 3作废 4退款 5冲正 6墓碑）",
            ),
            (
                "pending_state",
                "SMALLINT NOT NULL".to_owned(),
                "两阶段预留状态编码（0非预留 1待决 2已入账 3已作废）",
            ),
            (
                "expires_at_ms",
                "BIGINT NULL".to_owned(),
                "预留过期截止时间戳（Unix 毫秒）",
            ),
            (
                "voided",
                "SMALLINT NOT NULL".to_owned(),
                "原流水是否已被冲正标记（0否 1是）",
            ),
            (
                "refunded_amount",
                "VARCHAR(32) NOT NULL".to_owned(),
                "累计已退款金额（32 位小写十六进制）",
            ),
            (
                "payload",
                format!("{blob} NOT NULL"),
                "Postcard 编码的转账原始记录载荷",
            ),
        ],
    );
    let tombstones_cols = render_columns(
        dialect,
        &[
            (
                "group_id",
                "VARCHAR(128) NOT NULL".to_owned(),
                "所属账本分片标识",
            ),
            (
                "target_transfer_id",
                "VARCHAR(32) NOT NULL".to_owned(),
                "被拦截的目标转账编号（32 位小写十六进制）",
            ),
            (
                "void_transfer_id",
                "VARCHAR(32) NOT NULL".to_owned(),
                "触发墓碑的冲正单编号（32 位小写十六进制）",
            ),
            (
                "timestamp_ms",
                "BIGINT NOT NULL".to_owned(),
                "墓碑写入时间戳（Unix 毫秒）",
            ),
        ],
    );

    let events_inline_index = if mysql {
        format!(
            ",\n    INDEX {events_idx} (group_id, commit_seq){}",
            inline_comment(dialect, EVENTS_GROUP_SEQ_INDEX_COMMENT)
        )
    } else {
        String::new()
    };

    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {groups} (\n    {groups_cols}\n){options}{}",
            table_comment(dialect, GROUPS_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {accounts} (\n    {accounts_cols},\n    PRIMARY KEY (group_id, account_id)\n){options}{}",
            table_comment(dialect, ACCOUNTS_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {events} (\n    {events_cols},\n    PRIMARY KEY (group_id, commit_seq){events_inline_index}\n){options}{}",
            table_comment(dialect, EVENTS_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {transfers} (\n    {transfers_cols},\n    PRIMARY KEY (group_id, transfer_id)\n){options}{}",
            table_comment(dialect, TRANSFERS_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {tombstones} (\n    {tombstones_cols},\n    PRIMARY KEY (group_id, target_transfer_id)\n){options}{}",
            table_comment(dialect, TOMBSTONES_TABLE_COMMENT)
        ),
    ];

    if !mysql {
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {events_idx} ON {events} (group_id, commit_seq)"
        ));
    }

    statements
}

fn render_columns(dialect: SqlDialect, cols: &[(&str, String, &str)]) -> String {
    cols.iter()
        .map(|(name, definition, comment)| {
            format!("{name} {definition}{}", inline_comment(dialect, comment))
        })
        .collect::<Vec<_>>()
        .join(",\n    ")
}

fn escape_comment(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\'', "''")
}

fn inline_comment(dialect: SqlDialect, text: &str) -> String {
    if dialect.is_mysql_family() {
        format!(" COMMENT '{}'", escape_comment(text))
    } else {
        String::new()
    }
}

fn table_comment(dialect: SqlDialect, text: &str) -> String {
    if dialect.is_mysql_family() {
        format!(" COMMENT = '{}'", escape_comment(text))
    } else {
        String::new()
    }
}
