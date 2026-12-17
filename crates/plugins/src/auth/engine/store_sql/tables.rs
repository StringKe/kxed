use std::collections::HashSet;

pub const AUTH_ENTITIES_TABLE: &str = "kxed_auth_entities";
pub const AUTH_EDGES_TABLE: &str = "kxed_auth_edges";
pub const AUTH_POLICIES_TABLE: &str = "kxed_auth_policies";
pub const AUTH_SYNC_STATE_TABLE: &str = "kxed_auth_sync_state";
pub const AUTH_MANIFESTS_TABLE: &str = "kxed_auth_manifests";
pub const AUTH_POLICY_TEMPLATES_TABLE: &str = "kxed_auth_policy_templates";
pub const AUTH_TEMPLATE_LINKS_TABLE: &str = "kxed_auth_template_links";

const MAX_SQL_IDENTIFIER_LEN: usize = 63;

/// [`AuthzTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AuthzTablesError {
    #[error("authz table prefix must not be empty")]
    EmptyPrefix,
    #[error("invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)")]
    InvalidIdentifier { field: &'static str, value: String },
    #[error(
        "duplicate authz table name: {name:?} (entities, edges and policies must be distinct)"
    )]
    DuplicateTableName { name: String },
}

fn is_valid_sql_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SQL_IDENTIFIER_LEN {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// `SqlEntityStore` 使用的 3 张表名配置；默认使用 `kxed_auth_entities` / `kxed_auth_edges` / `kxed_auth_policies`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthzTables {
    pub entities: String,
    pub edges: String,
    pub policies: String,
}

impl Default for AuthzTables {
    fn default() -> Self {
        Self {
            entities: AUTH_ENTITIES_TABLE.to_owned(),
            edges: AUTH_EDGES_TABLE.to_owned(),
            policies: AUTH_POLICIES_TABLE.to_owned(),
        }
    }
}

impl AuthzTables {
    /// 显式指定 3 张表名；严格校验每张表名符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        entities: impl Into<String>,
        edges: impl Into<String>,
        policies: impl Into<String>,
    ) -> Result<Self, AuthzTablesError> {
        let tables = Self {
            entities: entities.into(),
            edges: edges.into(),
            policies: policies.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成 3 张表名（如 `"app"` 或 `"app_"` -> `app_auth_entities` / `app_auth_edges` / `app_auth_policies`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, AuthzTablesError> {
        if prefix.is_empty() {
            return Err(AuthzTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(
            format!("{prefix}{sep}auth_entities"),
            format!("{prefix}{sep}auth_edges"),
            format!("{prefix}{sep}auth_policies"),
        )
    }

    /// 校验当前配置中的 3 张表名均合法且互不重复。
    pub fn validate(&self) -> Result<(), AuthzTablesError> {
        let entries = [
            ("entities", &self.entities),
            ("edges", &self.edges),
            ("policies", &self.policies),
        ];
        let mut seen = HashSet::with_capacity(entries.len());
        for (field, value) in entries {
            if !is_valid_sql_identifier(value) {
                return Err(AuthzTablesError::InvalidIdentifier {
                    field,
                    value: value.clone(),
                });
            }
            if !seen.insert(value.as_str()) {
                return Err(AuthzTablesError::DuplicateTableName {
                    name: value.clone(),
                });
            }
        }
        Ok(())
    }

    fn derived_table(&self, default_name: &str, suffix: &str) -> String {
        if self.entities == AUTH_ENTITIES_TABLE {
            return default_name.to_owned();
        }
        if let Some(stem) = self.entities.strip_suffix("_entities") {
            let candidate = format!("{stem}{suffix}");
            if is_valid_sql_identifier(&candidate)
                && candidate != self.entities
                && candidate != self.edges
                && candidate != self.policies
            {
                return candidate;
            }
        }
        let max_prefix = MAX_SQL_IDENTIFIER_LEN - suffix.len();
        let base = &self.entities[..self.entities.len().min(max_prefix)];
        format!("{base}{suffix}")
    }

    /// 返回持久化权威同步水位的元数据表名（随 `entities` 表前缀自动派生）。
    pub fn sync_state_table(&self) -> String {
        self.derived_table(AUTH_SYNC_STATE_TABLE, "_sync_state")
    }

    /// 返回持久化应用授权清单的独立表名（随 `entities` 表前缀自动派生）。
    pub fn manifests_table(&self) -> String {
        self.derived_table(AUTH_MANIFESTS_TABLE, "_manifests")
    }

    /// 返回持久化 Cedar 策略模板的表名（随 `entities` 表前缀自动派生）。
    pub fn policy_templates_table(&self) -> String {
        self.derived_table(AUTH_POLICY_TEMPLATES_TABLE, "_policy_templates")
    }

    /// 返回持久化 Cedar 策略模板链接的表名（随 `entities` 表前缀自动派生）。
    pub fn template_links_table(&self) -> String {
        self.derived_table(AUTH_TEMPLATE_LINKS_TABLE, "_template_links")
    }

    fn derived_index(table: &str, suffix: &str) -> String {
        let max_prefix = MAX_SQL_IDENTIFIER_LEN - suffix.len();
        let base = &table[..table.len().min(max_prefix)];
        format!("{base}{suffix}")
    }

    /// 返回 `policy_templates` 表按 `(revision)` 加速增量同步的索引名。
    pub fn policy_templates_revision_index(&self) -> String {
        Self::derived_index(&self.policy_templates_table(), "_revision")
    }

    /// 返回 `template_links` 表按 `(revision)` 加速增量同步的索引名。
    pub fn template_links_revision_index(&self) -> String {
        Self::derived_index(&self.template_links_table(), "_revision")
    }

    /// 返回 `template_links` 表按 `(template_id, deleted_at)` 加速级联删除的索引名。
    pub fn template_links_template_index(&self) -> String {
        Self::derived_index(&self.template_links_table(), "_tpl_deleted")
    }

    /// 返回 `edges` 表按 `(child_type, child_id, deleted_at)` 加速 `load_closure` 查询的联合索引名。
    pub fn edges_child_index(&self) -> String {
        Self::derived_index(&self.edges, "_child_deleted")
    }

    /// 返回 `edges` 表按 `(parent_type, parent_id, deleted_at)` 加速按父查边与级联删边的反向联合索引名。
    pub fn edges_parent_index(&self) -> String {
        Self::derived_index(&self.edges, "_parent_deleted")
    }

    /// 返回 `entities` 表按 `(revision)` 加速 `MAX(revision)` 与增量同步查询的索引名。
    pub fn entities_revision_index(&self) -> String {
        Self::derived_index(&self.entities, "_revision")
    }

    /// 返回 `entities` 表按 `(entity_type, deleted_at, created_at, entity_id)` 加速按创建时间分页的索引名。
    pub fn entities_type_created_index(&self) -> String {
        Self::derived_index(&self.entities, "_type_created")
    }

    /// 返回 `edges` 表按 `(revision)` 加速 `MAX(revision)` 与增量同步查询的索引名。
    pub fn edges_revision_index(&self) -> String {
        Self::derived_index(&self.edges, "_revision")
    }

    /// 返回 `policies` 表按 `(revision)` 加速 `MAX(revision)` 与增量同步查询的索引名。
    pub fn policies_revision_index(&self) -> String {
        Self::derived_index(&self.policies, "_revision")
    }
}
