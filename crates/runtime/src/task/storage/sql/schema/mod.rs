use super::driver::{Driver, Index};
use super::TaskStoreError;
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction};

mod catalog;
mod columns;
mod concurrent;
#[cfg(all(test, feature = "task-sqlite"))]
mod tests;

pub(super) use catalog::{unsupported_column, UNSUPPORTED_CONTROL_COLUMN};

/// 只有终态记录的 `expires` 大于 0；回收查询带上这条字面谓词才能使用保留索引。
pub(super) const RETAINED: &str = "expires > 0";

/// 领取将状态推进至执行中并写入正数 `lease_until`（直至释放或结算）；接管过期租约的分段携带该字面谓词以仅扫描带租约的行。
pub(super) const LEASED: &str = "lease_until > 0";

/// 状态码小于 6 表示任务未结束。due 部分索引仅收录未结束行，按主键查询须携带该字面谓词方可命中索引，避免统计信息过期时退化为索引跳跃扫描。
pub(super) const PENDING: &str = "state < 6";

const LEASE_INDEX: Index = Index {
    only: Some(LEASED),
    ..Index::new("kxed_task_lease", "namespace, state, lease_until, id")
};

/// 字面量须与 `FORMAT` 相同；启动格式扫描带上这条字面谓词才能使用格式索引。
pub(super) const OTHER_FORMAT: &str = "format_version <> 1";

/// 仅收录非当前格式行的部分索引（常规运行为空），避免收录全量行的前导 `namespace` 索引干扰新命名空间的领取规划；不支持部分索引的数据库跳过创建。
const FORMAT_INDEX: Index = Index {
    only: Some(OTHER_FORMAT),
    partial_only: true,
    ..Index::new("kxed_task_other_format", "namespace")
};

/// 死信列表按死信时刻翻页；部分索引只收录死信行，不支持部分索引的数据库靠前导 `state` 列定位。
const DEAD_INDEX: Index = Index {
    only: Some(DEAD),
    ..Index::new("kxed_task_dead", "namespace, state, dead_unix_ms, id")
};

/// 字面量须与死信状态码相同；死信查询带上这条字面谓词才能使用死信索引。
pub(super) const DEAD: &str = "state = 11";

/// 在已存在表上按需增量补建的扩展索引及所在表。
const ADDED_INDEXES: [(&str, &Index); 4] = [
    (super::TABLE, &LEASE_INDEX),
    (super::TABLE, &FORMAT_INDEX),
    (super::TABLE, &DEAD_INDEX),
    (
        super::cron::schema::TABLE,
        &super::cron::schema::DECLARED_INDEX,
    ),
];

fn builds(driver: &dyn Driver, index: &Index) -> bool {
    !index.partial_only || driver.partial_indexes()
}

/// 表、索引与审计列都齐全时只读目录，不执行 DDL。
pub(super) async fn initialize(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<(), TaskStoreError> {
    let catalog = catalog::inspect(database, driver, kind).await?;
    if catalog.complete() {
        return Ok(());
    }
    // 扩展索引可能引用扩展列，存在缺列时交由迁移事务在补列之后统一创建。
    if catalog.objects
        && catalog.missing.is_empty()
        && !catalog.indexes.is_empty()
        && concurrent::add(database, driver, kind).await?
    {
        return Ok(());
    }
    let lock = driver.migration_lock();
    let unbounded = driver.unbounded_ddl();
    if lock.is_none() && unbounded.is_none() {
        return migrate_all(database, driver, kind).await;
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
        migrated = migrate_all(&transaction, driver, kind).await;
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
) -> Result<(), TaskStoreError> {
    let catalog = catalog::inspect(database, driver, kind).await?;
    if catalog.complete() {
        return Ok(());
    }
    if !catalog.objects {
        migrate(database, driver, kind).await?;
        super::cron::schema::migrate(database, driver, kind).await?;
        super::graph::schema::migrate(database, driver, kind).await?;
        columns::add(database, driver, kind, &catalog.missing).await?;
    } else {
        columns::add(database, driver, kind, &catalog.missing).await?;
        for (table, index) in &catalog.indexes {
            add_index(database, driver, kind, table, index).await?;
        }
    }
    if catalog::inspect(database, driver, kind).await?.complete() {
        Ok(())
    } else {
        Err(TaskStoreError::CorruptRecord)
    }
}

async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<(), TaskStoreError> {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let options = dialect.table_options;
    let audit = audit_column_definitions(dialect.audit, kind);
    let trace = catalog::trace_type(dialect.audit);
    // 部分索引避免无幂等键接纳额外写入幂等与保留 B-tree；主键以 id 为首列，防止新命名空间统计信息过期时领取退化为全命名空间扫描。
    let indexes: Vec<Index> = [
        Index {
            unique: true,
            only: Some("idempotency IS NOT NULL"),
            ..Index::new("kxed_task_idempotency", "namespace, idempotency")
        },
        Index {
            only: Some(PENDING),
            ..Index::new(
                "kxed_task_due",
                "namespace, state, priority, due_unix_ms, id",
            )
        },
        Index {
            only: Some(RETAINED),
            ..Index::new("kxed_task_retention", "namespace, expires, id")
        },
        LEASE_INDEX,
        FORMAT_INDEX,
        DEAD_INDEX,
    ]
    .into_iter()
    .filter(|index| builds(driver, index))
    .collect();
    let (indexes, statements) = driver.indexes("kxed_task_records", &indexes);
    let statement = format!(
        "CREATE TABLE IF NOT EXISTS kxed_task_records (
            namespace VARCHAR(128) NOT NULL,
            id VARCHAR(32) NOT NULL,
            incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            kind BIGINT NOT NULL,
            name VARCHAR(512) NOT NULL,
            version BIGINT NOT NULL,
            input {binary} NOT NULL,
            due_unix_ms BIGINT NOT NULL,
            scheduled BIGINT NOT NULL,
            state BIGINT NOT NULL,
            idempotency VARCHAR(64),
            fingerprint VARCHAR(64) NOT NULL,
            generation BIGINT NOT NULL,
            owner VARCHAR(32),
            lease_until BIGINT NOT NULL,
            result {binary},
            expires BIGINT NOT NULL,
            cp_generation BIGINT NOT NULL DEFAULT 0,
            cp_attempt BIGINT NOT NULL DEFAULT 0,
            cp_sequence BIGINT NOT NULL DEFAULT 0,
            unexplained BIGINT NOT NULL DEFAULT 0,
            dead_unix_ms BIGINT NOT NULL DEFAULT 0,
            priority BIGINT NOT NULL DEFAULT 0,
            trace_parent {trace} NULL,
            exclusive_key VARCHAR(128) NULL,
            exclusive_mode BIGINT NOT NULL DEFAULT 0,
            {audit},
            PRIMARY KEY (id, namespace){indexes}
        ){options}"
    );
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

/// 为基础索引齐全的表补建缺失的扩展索引。
async fn add_index(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    table: &str,
    index: &Index,
) -> Result<(), TaskStoreError> {
    added(
        database,
        driver,
        kind,
        || driver.add_index(table, index),
        |catalog| catalog.lacks(index),
    )
    .await
}

/// 另一进程同名 DDL 尚未在目录可见时重发的间隔。
const DUPLICATE_RETRY: std::time::Duration = std::time::Duration::from_millis(100);

/// 在已存在表上补建列或索引：无迁移锁时若并发进程已先创建则复查放行；TiDB 后台 DDL 尚未在目录可见时报重复错误则短暂等待后重试（总耗时受 `startup_timeout` 约束）。
async fn added(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    statement: impl Fn() -> String,
    missing: impl Fn(&catalog::Catalog) -> bool,
) -> Result<(), TaskStoreError> {
    loop {
        let Err(error) = database.execute_unprepared(&statement()).await else {
            return Ok(());
        };
        if driver.migration_lock().is_some() {
            return Err(crate::task::storage::backend::unavailable(error));
        }
        if !missing(&catalog::inspect(database, driver, kind).await?) {
            return Ok(());
        }
        if !driver.duplicate_object(&error) {
            return Err(crate::task::storage::backend::unavailable(error));
        }
        tokio::time::sleep(DUPLICATE_RETRY).await;
    }
}
