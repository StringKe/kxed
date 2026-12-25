//! 授权引擎 SQL 表在 MySQL / TiDB 上的中文表、列与索引注释。

use super::SqlEntityStore;
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use kxed_core::auth::AuthzError;
use sea_orm::DbBackend;

pub(super) const ENTITIES_TABLE_COMMENT: &str = "授权实体：Cedar 实体快照与状态，每行一个实体";
pub(super) const EDGES_TABLE_COMMENT: &str = "授权关系：子实体指向父实体的归属边，支持到期与软删除";
pub(super) const POLICIES_TABLE_COMMENT: &str = "授权策略：Cedar 策略源码与启用状态";
pub(super) const SYNC_STATE_TABLE_COMMENT: &str = "授权同步状态：记录权威修订水位与权威节点标识";
pub(super) const MANIFESTS_TABLE_COMMENT: &str = "应用授权清单：每个应用一份当前授权清单快照";
pub(super) const POLICY_TEMPLATES_TABLE_COMMENT: &str = "策略模板：可下发给应用的 Cedar 策略模板";
pub(super) const TEMPLATE_LINKS_TABLE_COMMENT: &str =
    "策略模板链接：模板绑定到主体或资源的授权范围";

pub(super) const ENTITIES_REVISION_INDEX_COMMENT: &str = "按修订号增量同步实体";
pub(super) const ENTITIES_TYPE_CREATED_INDEX_COMMENT: &str =
    "按实体类型与创建时间分页，过滤已删除实体";
pub(super) const EDGES_CHILD_INDEX_COMMENT: &str = "按子实体查关系并过滤已删除边";
pub(super) const EDGES_PARENT_INDEX_COMMENT: &str = "按父实体反查关系，支撑级联删除";
pub(super) const EDGES_REVISION_INDEX_COMMENT: &str = "按修订号增量同步关系";
pub(super) const POLICIES_REVISION_INDEX_COMMENT: &str = "按修订号增量同步策略";
pub(super) const POLICY_TEMPLATES_REVISION_INDEX_COMMENT: &str = "按修订号增量同步策略模板";
pub(super) const TEMPLATE_LINKS_REVISION_INDEX_COMMENT: &str = "按修订号增量同步模板链接";
pub(super) const TEMPLATE_LINKS_TEMPLATE_INDEX_COMMENT: &str =
    "按模板查未删除链接，支撑删除模板时级联清理";

fn audit_columns() -> Vec<CommentedColumn> {
    [
        ("created_at", "BIGINT NOT NULL", "创建时刻，Unix 微秒 UTC"),
        ("created_by_id", "VARCHAR(256) NULL", "创建人 ID"),
        ("created_by_type", "VARCHAR(64) NULL", "创建人类型"),
        ("updated_at", "BIGINT NOT NULL", "更新时刻，Unix 微秒 UTC"),
        ("updated_by_id", "VARCHAR(256) NULL", "更新人 ID"),
        ("updated_by_type", "VARCHAR(64) NULL", "更新人类型"),
        ("deleted_at", "BIGINT NULL", "软删除时刻，NULL 表示未删除"),
        ("deleted_by_id", "VARCHAR(256) NULL", "删除人 ID"),
        ("deleted_by_type", "VARCHAR(64) NULL", "删除人类型"),
    ]
    .into_iter()
    .map(|(name, definition, comment)| CommentedColumn {
        name,
        definition: definition.into(),
        comment,
    })
    .collect()
}

fn col(name: &'static str, definition: &str, comment: &'static str) -> CommentedColumn {
    CommentedColumn {
        name,
        definition: definition.into(),
        comment,
    }
}

fn index(name: String, columns: &'static str, comment: &'static str) -> CommentedIndex {
    CommentedIndex {
        name,
        unique: false,
        columns,
        comment,
    }
}

/// 为已存在的 MySQL / TiDB 授权引擎表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_comments(store: &SqlEntityStore) -> Result<(), AuthzError> {
    if store.db.get_database_backend() != DbBackend::MySql {
        return Ok(());
    }
    let dialect = crate::seaorm::dialect(&store.db)
        .await
        .map_err(|err| AuthzError::Unavailable(format!("detect authz dialect failed: {err}")))?;
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let derived = [
        store.tables.sync_state_table(),
        store.tables.manifests_table(),
        store.tables.policy_templates_table(),
        store.tables.template_links_table(),
    ];
    for spec in specs(&store.tables, &derived) {
        comments::ensure(&store.db, dialect, &spec)
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("ensure authz comments failed: {err}"))
            })?;
    }
    Ok(())
}

pub(super) fn all_indexes(
    tables: &super::AuthzTables,
) -> Vec<(String, String, &'static str, &'static str)> {
    let derived = [
        tables.sync_state_table(),
        tables.manifests_table(),
        tables.policy_templates_table(),
        tables.template_links_table(),
    ];
    specs(tables, &derived)
        .into_iter()
        .flat_map(|spec| {
            let table = spec.table.to_owned();
            spec.indexes
                .into_iter()
                .map(move |idx| (table.clone(), idx.name, idx.columns, idx.comment))
        })
        .collect()
}

fn specs<'a>(tables: &'a super::AuthzTables, derived: &'a [String; 4]) -> Vec<TableComments<'a>> {
    let [
        sync_state_table,
        manifests_table,
        policy_templates_table,
        template_links_table,
    ] = derived;
    let mut entities = vec![
        col("entity_type", "VARCHAR(128) NOT NULL", "实体类型"),
        col("entity_id", "VARCHAR(256) NOT NULL", "实体标识"),
        col("attrs_json", "TEXT NOT NULL", "实体属性 JSON"),
        col("metadata_json", "TEXT NOT NULL", "实体扩展元数据 JSON"),
        col(
            "status",
            "VARCHAR(32) NOT NULL DEFAULT 'active'",
            "实体状态 active/deprecated",
        ),
        col(
            "replaced_by_type",
            "VARCHAR(128) NULL",
            "替代实体的类型，仅废弃实体有值",
        ),
        col(
            "replaced_by_id",
            "VARCHAR(256) NULL",
            "替代实体的标识，仅废弃实体有值",
        ),
        col(
            "revision",
            "BIGINT NOT NULL DEFAULT 0",
            "全局单调递增修订号，用于增量同步",
        ),
    ];
    entities.extend(audit_columns());
    let mut edges = vec![
        col(
            "child_type",
            "VARCHAR(128) NOT NULL",
            "子实体类型（关系持有方）",
        ),
        col("child_id", "VARCHAR(256) NOT NULL", "子实体标识"),
        col(
            "parent_type",
            "VARCHAR(128) NOT NULL",
            "父实体类型（关系指向方）",
        ),
        col("parent_id", "VARCHAR(256) NOT NULL", "父实体标识"),
        col(
            "expires_at_us",
            "BIGINT NULL",
            "关系到期时刻，Unix 微秒 UTC，NULL 表示永久",
        ),
        col("granted_by_type", "VARCHAR(64) NOT NULL", "授权人类型"),
        col("granted_by_id", "VARCHAR(256) NOT NULL", "授权人标识"),
        col("reason", "TEXT NOT NULL", "授予原因"),
        col(
            "revision",
            "BIGINT NOT NULL DEFAULT 0",
            "全局单调递增修订号",
        ),
    ];
    edges.extend(audit_columns());
    let mut policies = vec![
        col("policy_id", "VARCHAR(191) NOT NULL", "策略唯一标识"),
        col("source", "TEXT NOT NULL", "Cedar 策略源码"),
        col("revision", "BIGINT NOT NULL", "全局单调递增修订号"),
        col("enabled", "BOOLEAN NOT NULL DEFAULT TRUE", "是否启用"),
    ];
    policies.extend(audit_columns());
    let sync_state = vec![
        col(
            "state_key",
            "VARCHAR(64) NOT NULL",
            "同步水位键：hub 为权威水位，authority 为自身权威 ID",
        ),
        col(
            "authoritative_revision",
            "BIGINT NOT NULL DEFAULT 0",
            "已应用的权威修订号",
        ),
        col(
            "authority_id",
            "VARCHAR(64) NULL",
            "权威节点 ID，防止双主写入",
        ),
        col("updated_at", "BIGINT NOT NULL", "更新时刻，Unix 微秒 UTC"),
    ];
    let manifests = vec![
        col("app_slug", "VARCHAR(128) NOT NULL", "应用短名"),
        col("build_version", "VARCHAR(128) NOT NULL", "应用构建版本"),
        col("digest", "VARCHAR(128) NOT NULL", "授权清单内容摘要"),
        col("manifest_json", "MEDIUMTEXT NOT NULL", "授权清单 JSON"),
        col(
            "revision",
            "BIGINT NOT NULL DEFAULT 0",
            "全局单调递增修订号",
        ),
        col("updated_at", "BIGINT NOT NULL", "更新时刻，Unix 微秒 UTC"),
    ];
    let mut policy_templates = vec![
        col("template_id", "VARCHAR(191) NOT NULL", "策略模板唯一标识"),
        col(
            "app_slug",
            "VARCHAR(128) NULL",
            "所属应用短名，NULL 表示通用模板",
        ),
        col("source", "TEXT NOT NULL", "Cedar 策略模板源码"),
        col("revision", "BIGINT NOT NULL", "全局单调递增修订号"),
        col("enabled", "BOOLEAN NOT NULL DEFAULT TRUE", "是否启用"),
    ];
    policy_templates.extend(audit_columns());
    let mut template_links = vec![
        col("link_id", "VARCHAR(191) NOT NULL", "模板链接唯一标识"),
        col("template_id", "VARCHAR(191) NOT NULL", "关联的策略模板 ID"),
        col(
            "principal_type",
            "VARCHAR(128) NULL",
            "适用主体类型，NULL 表示任意主体",
        ),
        col("principal_id", "VARCHAR(256) NULL", "适用主体标识"),
        col("resource_type", "VARCHAR(128) NULL", "适用资源类型"),
        col("resource_id", "VARCHAR(256) NULL", "适用资源标识"),
        col(
            "expires_at_us",
            "BIGINT NULL",
            "链接到期时刻，Unix 微秒 UTC，NULL 表示永久",
        ),
        col("granted_by_type", "VARCHAR(64) NOT NULL", "授权人类型"),
        col("granted_by_id", "VARCHAR(256) NOT NULL", "授权人标识"),
        col("reason", "TEXT NOT NULL", "授予原因"),
        col(
            "revision",
            "BIGINT NOT NULL DEFAULT 0",
            "全局单调递增修订号",
        ),
    ];
    template_links.extend(audit_columns());
    vec![
        TableComments {
            table: &tables.entities,
            comment: ENTITIES_TABLE_COMMENT,
            columns: entities,
            indexes: vec![
                index(
                    tables.entities_revision_index(),
                    "revision",
                    ENTITIES_REVISION_INDEX_COMMENT,
                ),
                index(
                    tables.entities_type_created_index(),
                    "entity_type, deleted_at, created_at, entity_id",
                    ENTITIES_TYPE_CREATED_INDEX_COMMENT,
                ),
            ],
        },
        TableComments {
            table: &tables.edges,
            comment: EDGES_TABLE_COMMENT,
            columns: edges,
            indexes: vec![
                index(
                    tables.edges_child_index(),
                    "child_type, child_id, deleted_at",
                    EDGES_CHILD_INDEX_COMMENT,
                ),
                index(
                    tables.edges_parent_index(),
                    "parent_type, parent_id, deleted_at",
                    EDGES_PARENT_INDEX_COMMENT,
                ),
                index(
                    tables.edges_revision_index(),
                    "revision",
                    EDGES_REVISION_INDEX_COMMENT,
                ),
            ],
        },
        TableComments {
            table: &tables.policies,
            comment: POLICIES_TABLE_COMMENT,
            columns: policies,
            indexes: vec![index(
                tables.policies_revision_index(),
                "revision",
                POLICIES_REVISION_INDEX_COMMENT,
            )],
        },
        TableComments {
            table: sync_state_table,
            comment: SYNC_STATE_TABLE_COMMENT,
            columns: sync_state,
            indexes: Vec::new(),
        },
        TableComments {
            table: manifests_table,
            comment: MANIFESTS_TABLE_COMMENT,
            columns: manifests,
            indexes: Vec::new(),
        },
        TableComments {
            table: policy_templates_table,
            comment: POLICY_TEMPLATES_TABLE_COMMENT,
            columns: policy_templates,
            indexes: vec![index(
                tables.policy_templates_revision_index(),
                "revision",
                POLICY_TEMPLATES_REVISION_INDEX_COMMENT,
            )],
        },
        TableComments {
            table: template_links_table,
            comment: TEMPLATE_LINKS_TABLE_COMMENT,
            columns: template_links,
            indexes: vec![
                index(
                    tables.template_links_revision_index(),
                    "revision",
                    TEMPLATE_LINKS_REVISION_INDEX_COMMENT,
                ),
                index(
                    tables.template_links_template_index(),
                    "template_id, deleted_at",
                    TEMPLATE_LINKS_TEMPLATE_INDEX_COMMENT,
                ),
            ],
        },
    ]
}
