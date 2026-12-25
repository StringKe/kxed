use super::driver::{Driver, Index};
use super::{TaskStoreError, TaskTables};
use kxed_core::audit::{ActorIdKind, audit_column_definitions};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction};

pub(super) mod catalog;
pub(in crate::task::storage::sql) mod comments;
#[cfg(feature = "task-postgres")]
mod concurrent;
#[cfg(feature = "task-mysql")]
mod mysql;
#[cfg(all(test, feature = "task-sqlite"))]
mod tests;
mod unique;

/// 只有终态记录的 `expires` 大于 0；回收查询带上这条字面谓词才能使用保留索引。
pub(super) const RETAINED: &str = "expires > 0";

/// 领取将状态推进至执行中并写入正数 `lease_until`（直至释放或结算）；接管过期租约的分段携带该字面谓词以仅扫描带租约的行。
pub(super) const LEASED: &str = "lease_until > 0";

/// 状态码小于 6 表示任务未结束。due 部分索引仅收录未结束行，按主键查询须携带该字面谓词方可命中索引，避免统计信息过期时退化为索引跳跃扫描。
pub(super) const PENDING: &str = "state < 6";

/// 字面量须与 `FORMAT` 相同；启动格式扫描带上这条字面谓词才能使用格式索引。
pub(super) const OTHER_FORMAT: &str = "format_version <> 1";

/// 字面量须与死信状态码相同；死信查询带上这条字面谓词才能使用死信索引。
pub(super) const DEAD: &str = "state = 11";

fn record_indexes(tables: &TaskTables) -> [Index; 6] {
    // 部分索引避免无幂等键接纳额外写入幂等与保留 B-tree；主键以 id 为首列，防止新命名空间统计信息过期时领取退化为全命名空间扫描。
    [
        Index {
            unique: true,
            only: Some("idempotency IS NOT NULL"),
            comment: "按命名空间与幂等键去重唯一索引",
            ..Index::new(tables.records_idempotency_index(), "namespace, idempotency")
        },
        Index {
            only: Some(PENDING),
            comment: "按状态优先级与到期时间领取待执行任务索引",
            ..Index::new(
                tables.records_due_index(),
                "namespace, state, priority, due_unix_ms, id",
            )
        },
        Index {
            only: Some(RETAINED),
            comment: "按终态过期时间扫描回收任务记录索引",
            ..Index::new(tables.records_retention_index(), "namespace, expires, id")
        },
        Index {
            only: Some(LEASED),
            comment: "按状态与租约到期时间接管过期租约索引",
            ..Index::new(
                tables.records_lease_index(),
                "namespace, state, lease_until, id",
            )
        },
        Index {
            only: Some(OTHER_FORMAT),
            partial_only: true,
            comment: "按命名空间扫描非当前格式版本记录索引",
            ..Index::new(tables.records_other_format_index(), "namespace")
        },
        Index {
            only: Some(DEAD),
            comment: "按死信时间分页查询死信任务索引",
            ..Index::new(
                tables.records_dead_index(),
                "namespace, state, dead_unix_ms, id",
            )
        },
    ]
}

fn indexes(tables: &TaskTables) -> impl Iterator<Item = (&str, Index)> {
    record_indexes(tables)
        .into_iter()
        .map(|index| (tables.records.as_str(), index))
        .chain(
            super::cron::schema::indexes(tables)
                .into_iter()
                .map(|index| (tables.cron_schedules.as_str(), index)),
        )
}

fn builds(driver: &dyn Driver, index: &Index) -> bool {
    !index.partial_only || driver.partial_indexes()
}

/// 表、索引与审计列都齐全时只读目录，不执行 DDL。
pub(super) async fn initialize(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    if catalog::is_complete(database, driver, kind, tables).await? {
        return Ok(());
    }
    #[cfg(feature = "task-postgres")]
    if matches!(
        database.inner,
        sea_orm::DatabaseConnectionType::SqlxPostgresPoolConnection(_)
    ) {
        concurrent::add(database, tables).await?;
    }
    let lock = driver.migration_lock();
    let unbounded = driver.unbounded_ddl();
    if lock.is_none() && unbounded.is_none() {
        return migrate_all(database, driver, kind, tables).await;
    }
    // 事务把全部 DDL 固定在同一条连接上，解除的等待上限不会落到其他连接。
    let transaction = super::transaction::begin(database, driver).await?;
    if let Some(unbounded) = unbounded {
        execute(&transaction, unbounded.enter).await?;
    }
    let mut migrated = match lock {
        Some(lock) => execute(&transaction, lock).await,
        None => Ok(()),
    };
    if migrated.is_ok() {
        migrated = migrate_all(&transaction, driver, kind, tables).await;
    }
    if let Some(leave) = unbounded.and_then(|unbounded| unbounded.leave) {
        let restored = execute(&transaction, leave).await;
        migrated = migrated.and(restored);
    }
    migrated?;
    transaction
        .commit()
        .await
        .map_err(|error| super::acquire::acquire_or_unavailable(database, error))
}

async fn execute(transaction: &DatabaseTransaction, statement: &str) -> Result<(), TaskStoreError> {
    transaction
        .execute_unprepared(statement)
        .await
        .map(drop)
        .map_err(crate::task::storage::backend::unavailable)
}

async fn migrate_all(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    if catalog::is_complete(database, driver, kind, tables).await? {
        return Ok(());
    }
    migrate(database, driver, kind, tables).await?;
    super::cron::schema::migrate(database, driver, kind, tables).await?;
    super::graph::schema::migrate(database, driver, kind, tables).await?;
    if catalog::is_complete(database, driver, kind, tables).await? {
        return Ok(());
    }
    #[cfg(feature = "task-mysql")]
    if database.get_database_backend() == sea_orm::DbBackend::MySql {
        mysql::add(database, driver, tables).await?;
        if catalog::is_complete(database, driver, kind, tables).await? {
            return Ok(());
        }
    }
    Err(TaskStoreError::CorruptRecord)
}

pub(super) fn records_table_ddl(
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> (String, Vec<String>) {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let options = comments::table_options(dialect, "后台任务执行与调度记录表");
    let audit = audit_column_definitions(dialect.audit, kind);
    let trace = catalog::trace_type(dialect.audit);
    let records = tables.records.as_str();
    let c = |text: &str| comments::inline_comment(dialect.audit, text);
    let indexes: Vec<_> = record_indexes(tables)
        .into_iter()
        .filter(|index| builds(driver, index))
        .collect();
    let (indexes, statements) = driver.indexes(records, &indexes);
    let statement = format!(
        "CREATE TABLE IF NOT EXISTS {records} (
            namespace VARCHAR(128) NOT NULL{c_ns},
            id VARCHAR(32) NOT NULL{c_id},
            incarnation VARCHAR(32) NOT NULL{c_inc},
            format_version BIGINT NOT NULL{c_fmt},
            kind BIGINT NOT NULL{c_kind},
            name VARCHAR(512) NOT NULL{c_name},
            version BIGINT NOT NULL{c_ver},
            input {binary} NOT NULL{c_in},
            due_unix_ms BIGINT NOT NULL{c_due},
            scheduled BIGINT NOT NULL{c_sched},
            state BIGINT NOT NULL{c_state},
            idempotency VARCHAR(64){c_idem},
            fingerprint VARCHAR(64) NOT NULL{c_fp},
            generation BIGINT NOT NULL{c_gen},
            owner VARCHAR(32){c_owner},
            lease_until BIGINT NOT NULL{c_lease},
            result {binary}{c_res},
            expires BIGINT NOT NULL{c_exp},
            cp_generation BIGINT NOT NULL DEFAULT 0{c_cp_gen},
            cp_attempt BIGINT NOT NULL DEFAULT 0{c_cp_att},
            cp_sequence BIGINT NOT NULL DEFAULT 0{c_cp_seq},
            unexplained BIGINT NOT NULL DEFAULT 0{c_unexp},
            dead_unix_ms BIGINT NOT NULL DEFAULT 0{c_dead},
            priority BIGINT NOT NULL DEFAULT 0{c_prio},
            trace_parent {trace} NULL{c_trace},
            exclusive_key VARCHAR(128) NULL{c_ex_key},
            exclusive_mode BIGINT NOT NULL DEFAULT 0{c_ex_mode},
            {audit},
            PRIMARY KEY (id, namespace){indexes}
        ){options}",
        c_ns = c("任务存储隔离命名空间"),
        c_id = c("任务唯一标识"),
        c_inc = c("任务实例代次标识"),
        c_fmt = c("记录二进制载荷格式版本号"),
        c_kind = c("任务类型哈希键"),
        c_name = c("任务声明名称"),
        c_ver = c("任务声明版本号"),
        c_in = c("编码后的任务输入载荷"),
        c_due = c("下次允许执行时间（Unix 毫秒）"),
        c_sched = c("任务创建或计划入队时间（Unix 毫秒）"),
        c_state = c("任务生命周期状态码"),
        c_idem = c("调用方幂等键"),
        c_fp = c("输入内容与参数摘要指纹"),
        c_gen = c("租约与状态推进版本号"),
        c_owner = c("当前持有租约的执行节点标识"),
        c_lease = c("当前租约到期时间（Unix 毫秒，0 表示无租约）"),
        c_res = c("编码后的执行结果或失败载荷"),
        c_exp = c("终态记录保留过期时间（Unix 毫秒，0 表示未终态）"),
        c_cp_gen = c("检查点所属租约代次"),
        c_cp_att = c("检查点对应的尝试次数"),
        c_cp_seq = c("检查点单调递增序号"),
        c_unexp = c("未明原因租约失联累计次数"),
        c_dead = c("进入死信状态时间（Unix 毫秒，0 表示非死信）"),
        c_prio = c("任务调度优先级（数值越小越优先）"),
        c_trace = c("分布式追踪父上下文（W3C Trace Context 二进制）"),
        c_ex_key = c("任务互斥锁业务键"),
        c_ex_mode = c("互斥模式编码（0 表示无互斥）"),
    );
    (statement, statements)
}

async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let (statement, statements) = records_table_ddl(driver, kind, tables);
    database
        .execute_unprepared(&statement)
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    for statement in statements {
        database
            .execute_unprepared(&statement)
            .await
            .map_err(crate::task::storage::backend::unavailable)?;
    }
    Ok(())
}
