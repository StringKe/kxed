#[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
use kxed_core::database::derived_index_name;
use kxed_core::database::{prefixed_table_name, validate_distinct_table_names, TableNameError};

/// 默认会话记录表名。
pub const DEFAULT_SESSION_RECORDS_TABLE: &str = "kxed_session_records";
/// 默认会话并发租约表名。
pub const DEFAULT_SESSION_LEASES_TABLE: &str = "kxed_session_leases";

/// SQL 会话存储使用的两张物理表名，默认 `kxed_session_records` 与 `kxed_session_leases`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionTables {
    /// 会话记录表名。
    pub records: String,
    /// 同会话并发租约表名。
    pub leases: String,
}

impl Default for SessionTables {
    fn default() -> Self {
        Self {
            records: DEFAULT_SESSION_RECORDS_TABLE.to_owned(),
            leases: DEFAULT_SESSION_LEASES_TABLE.to_owned(),
        }
    }
}

impl SessionTables {
    /// 逐表指定表名并校验合法性与互异性。
    pub fn new(
        records: impl Into<String>,
        leases: impl Into<String>,
    ) -> Result<Self, TableNameError> {
        let tables = Self {
            records: records.into(),
            leases: leases.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成表名：`<prefix>_session_records` 与 `<prefix>_session_leases`（若前缀已带 `_` 则不重复添加）。
    pub fn with_prefix(prefix: &str) -> Result<Self, TableNameError> {
        let records = prefixed_table_name(prefix, "session_records")?;
        let leases = prefixed_table_name(prefix, "session_leases")?;
        Self::new(records, leases)
    }

    /// 校验全部表名均符合 SQL 标识符规范且互不重复。
    pub fn validate(&self) -> Result<(), TableNameError> {
        validate_distinct_table_names(&[self.records.as_str(), self.leases.as_str()])
    }

    #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
    pub(crate) fn records_expiry_index(&self) -> String {
        if self.records == DEFAULT_SESSION_RECORDS_TABLE {
            "kxed_session_record_expiry".to_owned()
        } else {
            derived_index_name(&self.records, "expiry")
        }
    }

    #[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
    pub(crate) fn leases_expiry_index(&self) -> String {
        if self.leases == DEFAULT_SESSION_LEASES_TABLE {
            "kxed_session_lease_expiry".to_owned()
        } else {
            derived_index_name(&self.leases, "expiry")
        }
    }
}
