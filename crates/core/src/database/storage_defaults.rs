//! 全局默认存储表前缀与审计表前缀契约：未单独覆写前缀的插件与任务表继承应用级默认值。

use super::{TableNameError, prefixed_table_name, validate_table_prefix};
use crate::plugin::AppState;
use serde::{Deserialize, Serialize};

/// 应用级全局存储表前缀默认值，可注入 [`AppState`] 供各 SQL 插件、任务表与审计存储统一读取。
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppStorageDefaults {
    /// 全局默认表前缀（未设置时由各组件沿用自身默认前缀，例如 `"kxed"`）。
    #[serde(default)]
    pub table_prefix: Option<String>,
    /// 审计相关表默认前缀（未设置时回退到 `table_prefix`，再为空则沿用审计组件默认前缀）。
    #[serde(default)]
    pub audit_table_prefix: Option<String>,
}

impl AppStorageDefaults {
    /// 创建不带覆写前缀的空默认配置。
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置全局默认表前缀，立即按 SQL 标识符规则校验。
    pub fn with_table_prefix(mut self, prefix: impl Into<String>) -> Result<Self, TableNameError> {
        let prefix = prefix.into();
        validate_table_prefix(&prefix)?;
        self.table_prefix = Some(prefix);
        Ok(self)
    }

    /// 设置审计相关表的独立默认前缀，立即按 SQL 标识符规则校验。
    pub fn with_audit_table_prefix(
        mut self,
        prefix: impl Into<String>,
    ) -> Result<Self, TableNameError> {
        let prefix = prefix.into();
        validate_table_prefix(&prefix)?;
        self.audit_table_prefix = Some(prefix);
        Ok(self)
    }

    /// 校验已反序列化的字段均满足 SQL 表前缀规则。
    pub fn validate(&self) -> Result<(), TableNameError> {
        if let Some(prefix) = self.table_prefix.as_deref() {
            validate_table_prefix(prefix)?;
        }
        if let Some(prefix) = self.audit_table_prefix.as_deref() {
            validate_table_prefix(prefix)?;
        }
        Ok(())
    }

    /// 读取全局默认表前缀。
    pub fn table_prefix(&self) -> Option<&str> {
        self.table_prefix.as_deref()
    }

    /// 读取审计表生效默认前缀（优先 `audit_table_prefix`，未设时回退 `table_prefix`）。
    pub fn audit_table_prefix(&self) -> Option<&str> {
        self.audit_table_prefix
            .as_deref()
            .or(self.table_prefix.as_deref())
    }

    /// 按「组件显式覆写 -> 全局 `table_prefix` -> 组件默认 `fallback`」顺序解析生效前缀。
    pub fn resolve_table_prefix<'a>(
        &'a self,
        override_prefix: Option<&'a str>,
        fallback: &'a str,
    ) -> &'a str {
        override_prefix
            .or(self.table_prefix.as_deref())
            .unwrap_or(fallback)
    }

    /// 按「审计组件显式覆写 -> 全局 `audit_table_prefix` -> 全局 `table_prefix` -> `fallback`」解析生效前缀。
    pub fn resolve_audit_table_prefix<'a>(
        &'a self,
        override_prefix: Option<&'a str>,
        fallback: &'a str,
    ) -> &'a str {
        override_prefix
            .or(self.audit_table_prefix())
            .unwrap_or(fallback)
    }

    /// 解析前缀并与 `suffix` 拼接为合法完整 SQL 表名。
    pub fn resolve_table_name(
        &self,
        override_prefix: Option<&str>,
        fallback_prefix: &str,
        suffix: &str,
    ) -> Result<String, TableNameError> {
        let prefix = self.resolve_table_prefix(override_prefix, fallback_prefix);
        prefixed_table_name(prefix, suffix)
    }

    /// 解析审计前缀并与 `suffix` 拼接为合法完整 SQL 审计表名。
    pub fn resolve_audit_table_name(
        &self,
        override_prefix: Option<&str>,
        fallback_prefix: &str,
        suffix: &str,
    ) -> Result<String, TableNameError> {
        let prefix = self.resolve_audit_table_prefix(override_prefix, fallback_prefix);
        prefixed_table_name(prefix, suffix)
    }

    /// 从 [`AppState`] 读取全局存储默认值；未注入时返回空默认值。
    pub fn from_state(state: &AppState) -> Self {
        state
            .get::<Self>()
            .map(|defaults| (*defaults).clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_defaults_resolve_precedence_and_validate_prefixes() {
        let defaults = AppStorageDefaults::new()
            .with_table_prefix("acme")
            .unwrap()
            .with_audit_table_prefix("acme_sec")
            .unwrap();
        assert_eq!(defaults.table_prefix(), Some("acme"));
        assert_eq!(defaults.audit_table_prefix(), Some("acme_sec"));
        assert_eq!(
            defaults.resolve_table_name(None, "kxed", "users").unwrap(),
            "acme_users"
        );
        assert_eq!(
            defaults
                .resolve_table_name(Some("custom"), "kxed", "users")
                .unwrap(),
            "custom_users"
        );
        assert_eq!(
            defaults
                .resolve_audit_table_name(None, "kxed", "audit_log")
                .unwrap(),
            "acme_sec_audit_log"
        );

        let shared_only = AppStorageDefaults::new().with_table_prefix("biz_").unwrap();
        assert_eq!(shared_only.audit_table_prefix(), Some("biz_"));
        assert_eq!(
            shared_only
                .resolve_audit_table_name(None, "kxed", "audit_log")
                .unwrap(),
            "biz_audit_log"
        );

        let empty = AppStorageDefaults::new();
        assert_eq!(
            empty
                .resolve_table_name(None, "kxed", "task_records")
                .unwrap(),
            "kxed_task_records"
        );
        assert!(
            AppStorageDefaults::new()
                .with_table_prefix("1bad-prefix")
                .is_err()
        );

        let state = AppState::default();
        assert_eq!(
            AppStorageDefaults::from_state(&state),
            AppStorageDefaults::new()
        );
        state.insert("app", defaults.clone()).unwrap();
        assert_eq!(AppStorageDefaults::from_state(&state), defaults);
    }
}
