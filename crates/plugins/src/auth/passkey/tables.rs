use kxed_core::database::{
    TableNameError, derived_index_name, prefixed_table_name, validate_table_name,
};

/// Passkey 默认数据表名；调用 `SqlPasskeyStore::ensure_schema` 时才建表。
pub const DEFAULT_PASSKEYS_TABLE: &str = "kxed_auth_passkeys";

/// [`super::SqlPasskeyStore`] 的表名配置，默认使用 [`DEFAULT_PASSKEYS_TABLE`]。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyTables {
    pub passkeys: String,
}

impl Default for PasskeyTables {
    fn default() -> Self {
        Self {
            passkeys: DEFAULT_PASSKEYS_TABLE.to_owned(),
        }
    }
}

impl PasskeyTables {
    /// 指定自定义表名并按 `kxed_core::database::validate_table_name` 校验。
    pub fn new(passkeys: impl Into<String>) -> Result<Self, TableNameError> {
        let passkeys = passkeys.into();
        validate_table_name(&passkeys)?;
        Ok(Self { passkeys })
    }

    /// 按统一前缀生成表名（如 `"app"` -> `"app_auth_passkeys"`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, TableNameError> {
        let passkeys = prefixed_table_name(prefix, "auth_passkeys")?;
        Ok(Self { passkeys })
    }

    pub fn validate(&self) -> Result<(), TableNameError> {
        validate_table_name(&self.passkeys)
    }

    /// `(subject, created_at)` 查询索引名（不超过 63 字节）。
    pub fn subject_index(&self) -> String {
        derived_index_name(&self.passkeys, "subject")
    }

    /// `credential_id_hash` 唯一索引名（不超过 63 字节）。
    pub fn credential_hash_index(&self) -> String {
        derived_index_name(&self.passkeys, "cred_hash")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_prefixed_table_names_validate() {
        let default = PasskeyTables::default();
        assert_eq!(default.passkeys, DEFAULT_PASSKEYS_TABLE);
        assert!(default.validate().is_ok());

        let prefixed = PasskeyTables::with_prefix("acme").unwrap();
        assert_eq!(prefixed.passkeys, "acme_auth_passkeys");
        assert!(validate_table_name(&prefixed.subject_index()).is_ok());
        assert!(validate_table_name(&prefixed.credential_hash_index()).is_ok());
    }

    #[test]
    fn rejects_invalid_table_names() {
        assert!(PasskeyTables::new("").is_err());
        assert!(PasskeyTables::new("bad-name").is_err());
        assert!(PasskeyTables::new("foo; DROP TABLE x").is_err());
        assert!(PasskeyTables::with_prefix("1invalid").is_err());
    }
}
