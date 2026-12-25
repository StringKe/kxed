use crate::task::storage::TaskStoreError;

const TABLE_IDENT_RULE: &str =
    "task table names must match ^[a-zA-Z_][a-zA-Z0-9_]{0,62}$ (1-63 ASCII identifier bytes)";
const TABLE_DUPLICATE_RULE: &str = "task table names must be distinct (case-insensitive)";
const TABLE_PREFIX_RULE: &str = "task table prefix must be non-empty and produce valid SQL identifiers (^[a-zA-Z_][a-zA-Z0-9_]{0,62}$)";

/// SQL 任务存储使用的 6 张表名配置；默认沿用 `kxed_*` 命名，支持按前缀批量派生或逐表覆写。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct TaskTables {
    pub records: String,
    pub cron_schedules: String,
    pub cron_occurrences: String,
    pub graphs: String,
    pub graph_children: String,
    pub control: String,
}

impl Default for TaskTables {
    fn default() -> Self {
        Self {
            records: "kxed_task_records".to_owned(),
            cron_schedules: "kxed_cron_schedules".to_owned(),
            cron_occurrences: "kxed_cron_occurrences".to_owned(),
            graphs: "kxed_task_graphs".to_owned(),
            graph_children: "kxed_task_graph_children".to_owned(),
            control: "kxed_task_control".to_owned(),
        }
    }
}

impl TaskTables {
    /// 逐表指定 6 张 SQL 表名并校验均为合法 SQL 标识符且互不重复。
    pub fn new(
        records: impl Into<String>,
        cron_schedules: impl Into<String>,
        cron_occurrences: impl Into<String>,
        graphs: impl Into<String>,
        graph_children: impl Into<String>,
        control: impl Into<String>,
    ) -> Result<Self, TaskStoreError> {
        let tables = Self {
            records: records.into(),
            cron_schedules: cron_schedules.into(),
            cron_occurrences: cron_occurrences.into(),
            graphs: graphs.into(),
            graph_children: graph_children.into(),
            control: control.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按前缀派生 6 张表名（如 `"app"` 或 `"app_"` 均派生为 `app_task_records`、`app_cron_schedules` 等），并校验全部表名合法。
    pub fn with_prefix(prefix: impl AsRef<str>) -> Result<Self, TaskStoreError> {
        let prefix = prefix.as_ref();
        if prefix.is_empty() {
            return Err(TaskStoreError::InvalidConfig(TABLE_PREFIX_RULE));
        }
        let base = if prefix.ends_with('_') {
            prefix.to_owned()
        } else {
            format!("{prefix}_")
        };
        let tables = Self {
            records: format!("{base}task_records"),
            cron_schedules: format!("{base}cron_schedules"),
            cron_occurrences: format!("{base}cron_occurrences"),
            graphs: format!("{base}task_graphs"),
            graph_children: format!("{base}task_graph_children"),
            control: format!("{base}task_control"),
        };
        tables
            .validate()
            .map_err(|_| TaskStoreError::InvalidConfig(TABLE_PREFIX_RULE))?;
        Ok(tables)
    }

    fn names(&self) -> [&str; 6] {
        [
            self.records.as_str(),
            self.cron_schedules.as_str(),
            self.cron_occurrences.as_str(),
            self.graphs.as_str(),
            self.graph_children.as_str(),
            self.control.as_str(),
        ]
    }

    pub(super) fn folded_names(&self, backend: sea_orm::DbBackend) -> Option<Self> {
        if backend != sea_orm::DbBackend::Postgres
            || !self
                .names()
                .iter()
                .any(|name| name.bytes().any(|b| b.is_ascii_uppercase()))
        {
            return None;
        }
        let [
            records,
            cron_schedules,
            cron_occurrences,
            graphs,
            graph_children,
            control,
        ] = self.names().map(str::to_ascii_lowercase);
        Some(Self {
            records,
            cron_schedules,
            cron_occurrences,
            graphs,
            graph_children,
            control,
        })
    }

    /// 校验 6 张表名均满足 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        let all = self.names();
        for name in all {
            if !is_valid_sql_ident(name) {
                return Err(TaskStoreError::InvalidConfig(TABLE_IDENT_RULE));
            }
        }
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                if a.eq_ignore_ascii_case(b) {
                    return Err(TaskStoreError::InvalidConfig(TABLE_DUPLICATE_RULE));
                }
            }
        }
        Ok(())
    }

    pub(super) fn audited_tables(&self) -> [&str; 5] {
        [
            self.records.as_str(),
            self.cron_schedules.as_str(),
            self.cron_occurrences.as_str(),
            self.graphs.as_str(),
            self.graph_children.as_str(),
        ]
    }

    pub(super) fn index_name(table: &str, suffix: &str) -> String {
        let full = format!("{table}_{suffix}");
        if full.len() <= 63 {
            return full;
        }
        let hash = blake3::hash(full.as_bytes()).to_hex();
        let short_hash = &hash.as_str()[..8];
        let max_prefix = 63 - 1 - short_hash.len();
        format!("{}_{short_hash}", &full[..max_prefix])
    }

    pub(super) fn records_idempotency_index(&self) -> String {
        Self::index_name(&self.records, "idempotency")
    }

    pub(super) fn records_due_index(&self) -> String {
        Self::index_name(&self.records, "due")
    }

    pub(super) fn records_retention_index(&self) -> String {
        Self::index_name(&self.records, "retention")
    }

    pub(super) fn records_lease_index(&self) -> String {
        Self::index_name(&self.records, "lease")
    }

    pub(super) fn records_other_format_index(&self) -> String {
        Self::index_name(&self.records, "other_format")
    }

    pub(super) fn records_dead_index(&self) -> String {
        Self::index_name(&self.records, "dead")
    }

    pub(super) fn cron_due_index(&self) -> String {
        Self::index_name(&self.cron_schedules, "due")
    }

    pub(super) fn cron_expiry_index(&self) -> String {
        Self::index_name(&self.cron_schedules, "expiry")
    }

    pub(super) fn cron_declared_index(&self) -> String {
        Self::index_name(&self.cron_schedules, "declared")
    }
}

fn is_valid_sql_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 63 {
        return false;
    }
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

#[cfg(test)]
#[path = "tables_tests.rs"]
mod tables_tests;
