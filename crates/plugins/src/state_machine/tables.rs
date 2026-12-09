#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
use kxed_core::database::derived_index_name;
use kxed_core::database::{prefixed_table_name, validate_distinct_table_names, TableNameError};

/// 默认状态机实例表名。
pub const DEFAULT_SM_INSTANCES_TABLE: &str = "kxed_sm_instances";
/// 默认状态机转移历史表名。
pub const DEFAULT_SM_TRANSITIONS_TABLE: &str = "kxed_sm_transitions";

/// SQL 状态机存储使用的两张物理表名，默认 `kxed_sm_instances` 与 `kxed_sm_transitions`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateMachineTables {
    /// 状态机实例表名。
    pub instances: String,
    /// 状态机转移历史表名。
    pub transitions: String,
}

impl Default for StateMachineTables {
    fn default() -> Self {
        Self {
            instances: DEFAULT_SM_INSTANCES_TABLE.to_owned(),
            transitions: DEFAULT_SM_TRANSITIONS_TABLE.to_owned(),
        }
    }
}

impl StateMachineTables {
    /// 逐表指定表名并校验合法性与互异性。
    pub fn new(
        instances: impl Into<String>,
        transitions: impl Into<String>,
    ) -> Result<Self, TableNameError> {
        let tables = Self {
            instances: instances.into(),
            transitions: transitions.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成表名：`<prefix>_sm_instances` 与 `<prefix>_sm_transitions`（若前缀已带 `_` 则不重复添加）。
    pub fn with_prefix(prefix: &str) -> Result<Self, TableNameError> {
        let instances = prefixed_table_name(prefix, "sm_instances")?;
        let transitions = prefixed_table_name(prefix, "sm_transitions")?;
        Self::new(instances, transitions)
    }

    /// 校验全部表名均符合 SQL 标识符规范且互不重复。
    pub fn validate(&self) -> Result<(), TableNameError> {
        validate_distinct_table_names(&[self.instances.as_str(), self.transitions.as_str()])
    }

    #[cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ))]
    pub(crate) fn transitions_idem_index(&self) -> String {
        if self.transitions == DEFAULT_SM_TRANSITIONS_TABLE {
            "kxed_sm_transitions_idem".to_owned()
        } else {
            derived_index_name(&self.transitions, "idem")
        }
    }
}
