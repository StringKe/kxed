use crate::auth::provider::OAuthProviderError;

pub const DEFAULT_OAUTH_CLIENTS_TABLE: &str = "kxed_oauth_clients";
pub const DEFAULT_OAUTH_AUTH_CODES_TABLE: &str = "kxed_oauth_auth_codes";
pub const DEFAULT_OAUTH_TOKENS_TABLE: &str = "kxed_oauth_tokens";
pub const DEFAULT_OAUTH_CONSENTS_TABLE: &str = "kxed_oauth_consents";
pub const DEFAULT_OAUTH_DEVICE_CODES_TABLE: &str = "kxed_oauth_device_codes";
pub const DEFAULT_OAUTH_LOGOUT_DELIVERIES_TABLE: &str = "kxed_oauth_logout_deliveries";

/// SQL 物理表名配置（支持按统一前缀派生，隔离多实例或多租户数据）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthProviderTables {
    pub clients: String,
    pub auth_codes: String,
    pub tokens: String,
    pub consents: String,
    pub device_codes: String,
    pub logout_deliveries: String,
}

impl Default for OAuthProviderTables {
    fn default() -> Self {
        Self {
            clients: DEFAULT_OAUTH_CLIENTS_TABLE.to_owned(),
            auth_codes: DEFAULT_OAUTH_AUTH_CODES_TABLE.to_owned(),
            tokens: DEFAULT_OAUTH_TOKENS_TABLE.to_owned(),
            consents: DEFAULT_OAUTH_CONSENTS_TABLE.to_owned(),
            device_codes: DEFAULT_OAUTH_DEVICE_CODES_TABLE.to_owned(),
            logout_deliveries: DEFAULT_OAUTH_LOGOUT_DELIVERIES_TABLE.to_owned(),
        }
    }
}

impl OAuthProviderTables {
    /// 按统一前缀（如 `"hub"`）派生 6 张物理表名。
    pub fn with_prefix(prefix: &str) -> Result<Self, OAuthProviderError> {
        let prefix = prefix.trim().trim_end_matches('_');
        validate_sql_identifier(prefix)?;
        let tables = Self {
            clients: format!("{prefix}_oauth_clients"),
            auth_codes: format!("{prefix}_oauth_auth_codes"),
            tokens: format!("{prefix}_oauth_tokens"),
            consents: format!("{prefix}_oauth_consents"),
            device_codes: format!("{prefix}_oauth_device_codes"),
            logout_deliveries: format!("{prefix}_oauth_logout_deliveries"),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 校验全部 6 张物理表名是否为安全 ASCII SQL 标识符。
    pub fn validate(&self) -> Result<(), OAuthProviderError> {
        for name in [
            &self.clients,
            &self.auth_codes,
            &self.tokens,
            &self.consents,
            &self.device_codes,
            &self.logout_deliveries,
        ] {
            validate_sql_identifier(name)?;
        }
        Ok(())
    }
}

fn validate_sql_identifier(name: &str) -> Result<(), OAuthProviderError> {
    let valid = !name.is_empty()
        && name.len() <= 63
        && name
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !valid {
        return Err(OAuthProviderError::invalid_config(format!(
            "invalid SQL table identifier: {name:?}"
        )));
    }
    Ok(())
}
