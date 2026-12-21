use super::TaskStoreError;
use crate::task::storage::sql::driver::{Driver, Index};
use crate::task::storage::sql::schema::comments::{inline_comment, table_options};
use crate::task::storage::sql::TaskTables;
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::ConnectionTrait;

pub(in crate::task::storage::sql) fn indexes(tables: &TaskTables) -> [Index; 3] {
    [
        Index {
            comment: "按状态与下次触发时间扫描到期定时计划索引",
            ..Index::new(tables.cron_due_index(), "namespace, state, next_due, id")
        },
        Index {
            comment: "按状态与过期时间清理终态定时计划索引",
            ..Index::new(tables.cron_expiry_index(), "namespace, state, expires, id")
        },
        Index {
            comment: "按任务声明定位同步定时计划索引",
            ..Index::new(
                tables.cron_declared_index(),
                "namespace, kind, name, version, state, id",
            )
        },
    ]
}

pub(in crate::task::storage::sql) fn create_table_ddls(
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> (String, String, Vec<String>) {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let schedules_options = table_options(dialect, "定时任务（Cron）调度计划表");
    let occurrences_options = table_options(dialect, "定时任务（Cron）触发实例记录表");
    let audit = audit_column_definitions(dialect.audit, kind);
    let schedules = tables.cron_schedules.as_str();
    let occurrences = tables.cron_occurrences.as_str();
    let c = |text: &str| inline_comment(dialect.audit, text);
    let (indexes, statements) = driver.indexes(schedules, &indexes(tables));
    let schedules_ddl = format!(
        "CREATE TABLE IF NOT EXISTS {schedules} (
            namespace VARCHAR(128) NOT NULL{c_ns},
            id VARCHAR(32) NOT NULL{c_id},
            incarnation VARCHAR(32) NOT NULL{c_inc},
            format_version BIGINT NOT NULL{c_fmt},
            kind BIGINT NOT NULL{c_kind},
            name VARCHAR(512) NOT NULL{c_name},
            version BIGINT NOT NULL{c_ver},
            input {binary} NOT NULL{c_in},
            fingerprint VARCHAR(64) NOT NULL{c_fp},
            first_due BIGINT NOT NULL{c_first},
            next_due BIGINT{c_next},
            state BIGINT NOT NULL{c_state},
            expires BIGINT NOT NULL{c_exp},
            {audit},
            PRIMARY KEY (id, namespace){indexes}
        ){schedules_options}",
        c_ns = c("任务存储隔离命名空间"),
        c_id = c("定时计划唯一标识"),
        c_inc = c("定时计划实例代次标识"),
        c_fmt = c("记录二进制载荷格式版本号"),
        c_kind = c("目标任务类型哈希键"),
        c_name = c("目标任务声明名称"),
        c_ver = c("目标任务声明版本号"),
        c_in = c("编码后的计划配置与任务载荷"),
        c_fp = c("计划定义摘要指纹"),
        c_first = c("首次计划触发时间（Unix 毫秒）"),
        c_next = c("下次计划触发时间（Unix 毫秒，空表示不再触发）"),
        c_state = c("定时计划状态码"),
        c_exp = c("终态计划保留过期时间（Unix 毫秒）"),
    );
    let occurrences_ddl = format!(
        "CREATE TABLE IF NOT EXISTS {occurrences} (
            namespace VARCHAR(128) NOT NULL{c_ns},
            schedule_id VARCHAR(32) NOT NULL{c_sid},
            incarnation VARCHAR(32) NOT NULL{c_inc},
            format_version BIGINT NOT NULL{c_fmt},
            scheduled_at BIGINT NOT NULL{c_sat},
            task_id VARCHAR(32) NOT NULL{c_tid},
            task_incarnation VARCHAR(32) NOT NULL{c_tinc},
            {audit},
            PRIMARY KEY (namespace, schedule_id, incarnation, scheduled_at),
            UNIQUE (namespace, task_id){c_uk}
        ){occurrences_options}",
        c_ns = c("任务存储隔离命名空间"),
        c_sid = c("所属定时计划标识"),
        c_inc = c("所属定时计划代次标识"),
        c_fmt = c("记录格式版本号"),
        c_sat = c("本次触发的计划时间点（Unix 毫秒）"),
        c_tid = c("对应派生的任务记录标识"),
        c_tinc = c("对应派生任务的实例代次标识"),
        c_uk = c("按命名空间与派生任务标识去重唯一索引"),
    );
    (schedules_ddl, occurrences_ddl, statements)
}

pub(in crate::task::storage::sql) async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let (schedules_ddl, occurrences_ddl, statements) = create_table_ddls(driver, kind, tables);
    database
        .execute_unprepared(&schedules_ddl)
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    database
        .execute_unprepared(&occurrences_ddl)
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
