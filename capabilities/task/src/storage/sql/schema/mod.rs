use super::driver::{Driver, Index};
use super::TaskStoreError;
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction};

mod catalog;
mod columns;
mod concurrent;
#[cfg(all(test, feature = "storage-sqlite"))]
mod tests;

pub(super) use catalog::{renamed_column, RENAMED_CONTROL_COLUMN};

/// 只有终态记录的 `expires` 大于 0；回收查询带上这条字面谓词才能使用保留索引。
pub(super) const RETAINED: &str = "expires > 0";

/// 领取把状态推进到执行中并写入正的 `lease_until`，此后直到释放或结束都保持为正；
/// 接管过期租约的领取分段带上这条字面谓词，才能只读过期的行而不逐行回表检查仍在执行的任务。
pub(super) const LEASED: &str = "lease_until > 0";

/// 状态码 6 起为终态。due 索引只收录未结束的行，不带这条字面谓词的按主键读取就无法选用它；
/// PostgreSQL 在新 namespace 统计过期时曾把 `namespace AND id IN (…)` 规划成 due 索引 skip scan。
pub(super) const PENDING: &str = "state < 6";

const LEASE_INDEX: Index = Index {
    only: Some(LEASED),
    ..Index::new("kxed_task_lease", "namespace, state, lease_until, id")
};

/// 字面量须与 `FORMAT` 相同；启动格式扫描带上这条字面谓词才能使用格式索引。
pub(super) const OTHER_FORMAT: &str = "format_version <> 1";

/// 收录全部记录且以 namespace 开头的索引会被新 namespace 的领取选中，所以只建只收录其他格式的部分索引，
/// 正常时为空；不支持部分索引的数据库不建，那里的全索引都以 namespace 开头，格式扫描本就只读本 namespace。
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

/// 晚于其余索引加入的索引与所在的表，在已有表上逐个补建。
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
    // 后加索引可能建在后加列上，缺列时索引留给迁移事务在补列之后建。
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
        .map_err(crate::storage::backend::unavailable)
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
    // 部分索引让无幂等键的接纳不写幂等与保留索引；同步提交每多改一棵 B-tree 就多写一页。
    // 主键以 id 开头：以 namespace 开头时，新 namespace 统计过期下主键与 due 索引估价相同，领取会扫整个 namespace。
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
        .map_err(crate::storage::backend::unavailable)?;
    for statement in statements {
        database
            .execute_unprepared(&statement)
            .await
            .map_err(crate::storage::backend::unavailable)?;
    }
    Ok(())
}

/// 只给其余索引齐全的表补建缺少的后加索引，不改动其他索引。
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

/// 在已有表上补建列或索引。没有迁移锁的数据库上另一进程可能先建了同一对象：复查到已存在即成功；
/// TiDB 的 DDL 由后台作业推进，同名作业未完成时报重复却在目录里看不到，等一会儿重发，直到可见或对方作业取消后自己建成。
/// 等待与迁移解除的锁等待上限一样不设期限，`connect` 由 `startup_timeout` 截止。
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
            return Err(crate::storage::backend::unavailable(error));
        }
        if !missing(&catalog::inspect(database, driver, kind).await?) {
            return Ok(());
        }
        if !driver.duplicate_object(&error) {
            return Err(crate::storage::backend::unavailable(error));
        }
        tokio::time::sleep(DUPLICATE_RETRY).await;
    }
}
