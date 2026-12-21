use super::TaskStoreError;
use crate::task::storage::sql::driver::Driver;
use crate::task::storage::sql::schema::comments::{inline_comment, table_options};
use crate::task::storage::sql::TaskTables;
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::ConnectionTrait;

pub(in crate::task::storage::sql) fn create_table_ddls(
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> (String, String) {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let key = dialect.graph_key;
    let graphs_options = table_options(dialect, "分布式任务图（Map/Reduce）根状态表");
    let children_options = table_options(dialect, "分布式任务图子任务映射表");
    let audit = audit_column_definitions(dialect.audit, kind);
    let graphs = tables.graphs.as_str();
    let children = tables.graph_children.as_str();
    let c = |text: &str| inline_comment(dialect.audit, text);
    let graphs_ddl = format!(
        "CREATE TABLE IF NOT EXISTS {graphs} (
            namespace VARCHAR(128) NOT NULL{c_ns},
            root_id VARCHAR(32) NOT NULL{c_rid},
            root_incarnation VARCHAR(32) NOT NULL{c_rinc},
            format_version BIGINT NOT NULL{c_fmt},
            mode BIGINT NOT NULL{c_mode},
            child_kind BIGINT NOT NULL{c_ckind},
            child_name VARCHAR(512) NOT NULL{c_cname},
            child_version BIGINT NOT NULL{c_cver},
            child_result_bytes BIGINT NOT NULL{c_crb},
            max_children BIGINT NOT NULL{c_mc},
            max_bytes BIGINT NOT NULL{c_mb},
            max_in_flight BIGINT NOT NULL{c_mif},
            reorder_window BIGINT NOT NULL{c_rw},
            cancelled_child_result {binary} NOT NULL{c_ccr},
            phase BIGINT NOT NULL{c_phase},
            sealed BIGINT NOT NULL{c_sealed},
            emitted BIGINT NOT NULL{c_emitted},
            reserved_bytes BIGINT NOT NULL{c_rb},
            mapper_state {binary}{c_ms},
            {audit},
            PRIMARY KEY (namespace, root_id, root_incarnation)
        ){graphs_options}",
        c_ns = c("任务存储隔离命名空间"),
        c_rid = c("根任务唯一标识"),
        c_rinc = c("根任务实例代次标识"),
        c_fmt = c("记录二进制载荷格式版本号"),
        c_mode = c("任务图编排模式编码"),
        c_ckind = c("子任务类型哈希键"),
        c_cname = c("子任务声明名称"),
        c_cver = c("子任务声明版本号"),
        c_crb = c("单个子任务结果字节上限"),
        c_mc = c("允许派生的最大子任务数量"),
        c_mb = c("整图聚合结果总字节上限"),
        c_mif = c("同时在途执行的子任务并发上限"),
        c_rw = c("有序归并缓冲窗口大小"),
        c_ccr = c("取消态子任务占位结果编码"),
        c_phase = c("任务图当前执行阶段编码"),
        c_sealed = c("任务图是否已封口不再新增子任务（0/1）"),
        c_emitted = c("已派生的子任务累计数量"),
        c_rb = c("已预占的子任务结果总字节数"),
        c_ms = c("编码后的映射器检查点状态"),
    );
    let children_ddl = format!(
        "CREATE TABLE IF NOT EXISTS {children} (
            namespace VARCHAR(128) NOT NULL{c_ns},
            root_id VARCHAR(32) NOT NULL{c_rid},
            root_incarnation VARCHAR(32) NOT NULL{c_rinc},
            format_version BIGINT NOT NULL{c_fmt},
            ordinal BIGINT NOT NULL{c_ord},
            child_key {key} NOT NULL{c_ckey},
            task_id VARCHAR(32) NOT NULL{c_tid},
            task_incarnation VARCHAR(32) NOT NULL{c_tinc},
            input_digest VARCHAR(64) NOT NULL{c_dig},
            {audit},
            PRIMARY KEY (namespace, root_id, root_incarnation, ordinal),
            UNIQUE (namespace, root_id, root_incarnation, child_key){c_uk_key},
            UNIQUE (namespace, task_id, task_incarnation){c_uk_task}
        ){children_options}",
        c_ns = c("任务存储隔离命名空间"),
        c_rid = c("所属根任务标识"),
        c_rinc = c("所属根任务实例代次标识"),
        c_fmt = c("记录格式版本号"),
        c_ord = c("子任务在图中的顺序编号"),
        c_ckey = c("子任务业务幂等键二进制编码"),
        c_tid = c("对应子任务记录标识"),
        c_tinc = c("对应子任务实例代次标识"),
        c_dig = c("子任务输入内容摘要指纹"),
        c_uk_key = c("按根任务与子任务业务键去重唯一索引"),
        c_uk_task = c("按命名空间与子任务实例去重唯一索引"),
    );
    (graphs_ddl, children_ddl)
}

pub(in crate::task::storage::sql) async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let (graphs_ddl, children_ddl) = create_table_ddls(driver, kind, tables);
    database
        .execute_unprepared(&graphs_ddl)
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    database
        .execute_unprepared(&children_ddl)
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    Ok(())
}
