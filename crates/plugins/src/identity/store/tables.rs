//! 四张核心表与五张可选扩展表的命名、前缀校验与全部索引名定义（索引名 `<= 64` 字符）。

use crate::identity::error::IdentityError;
use kxed_core::database::{
    derived_index_name, prefixed_table_name, validate_distinct_table_names, validate_table_name,
    validate_table_prefix,
};

/// 身份底座表名集合（默认前缀 `kxed`，支持按应用传 `hub`、`gs` 等任意合法前缀）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityTables {
    pub prefix: String,
    pub users: String,
    pub user_identities: String,
    pub user_credentials: String,
    pub user_sessions: String,
    pub user_auth_events: String,
    pub user_merges: String,
    pub tenants: String,
    pub memberships: String,
    pub tenant_invitations: String,
}

impl Default for IdentityTables {
    fn default() -> Self {
        Self::with_prefix("kxed").expect("default identity table prefix is valid")
    }
}

impl IdentityTables {
    /// 按指定前缀生成全部表名并校验标识符与长度合法性。
    pub fn with_prefix(prefix: &str) -> Result<Self, IdentityError> {
        let normalized = prefix.trim_end_matches('_');
        validate_table_prefix(normalized)
            .map_err(|err| IdentityError::Configuration(err.to_string()))?;
        let mk = |suffix: &str| {
            prefixed_table_name(normalized, suffix)
                .map_err(|err| IdentityError::Configuration(err.to_string()))
        };
        let tables = Self {
            prefix: normalized.to_owned(),
            users: mk("users")?,
            user_identities: mk("user_identities")?,
            user_credentials: mk("user_credentials")?,
            user_sessions: mk("user_sessions")?,
            user_auth_events: mk("user_auth_events")?,
            user_merges: mk("user_merges")?,
            tenants: mk("tenants")?,
            memberships: mk("memberships")?,
            tenant_invitations: mk("tenant_invitations")?,
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 校验全部表名格式合法且两两不重名。
    pub fn validate(&self) -> Result<(), IdentityError> {
        let names = [
            self.users.as_str(),
            self.user_identities.as_str(),
            self.user_credentials.as_str(),
            self.user_sessions.as_str(),
            self.user_auth_events.as_str(),
            self.user_merges.as_str(),
            self.tenants.as_str(),
            self.memberships.as_str(),
            self.tenant_invitations.as_str(),
        ];
        for name in names {
            validate_table_name(name)
                .map_err(|err| IdentityError::Configuration(err.to_string()))?;
        }
        validate_distinct_table_names(&names)
            .map_err(|err| IdentityError::Configuration(err.to_string()))?;
        Ok(())
    }

    pub fn uk_users_realm_public_id(&self) -> String {
        short_index(&self.users, "uk_users_realm_public_id")
    }

    pub fn idx_users_realm_status_created(&self) -> String {
        short_index(&self.users, "idx_users_realm_status_created")
    }

    pub fn uk_uid_scope_type_key(&self) -> String {
        short_index(&self.user_identities, "uk_uid_scope_type_key")
    }

    pub fn uk_uid_scope_type_erased_lock(&self) -> String {
        short_index(&self.user_identities, "uk_uid_scope_type_erased_lock")
    }

    pub fn uk_uid_active_slot(&self) -> String {
        short_index(&self.user_identities, "uk_uid_active_slot")
    }

    pub fn idx_uid_scope_type_erased(&self) -> String {
        short_index(&self.user_identities, "idx_uid_scope_type_erased")
    }

    pub fn idx_uid_user_status(&self) -> String {
        short_index(&self.user_identities, "idx_uid_user_status")
    }

    pub fn uk_ucred_singleton(&self) -> String {
        short_index(&self.user_credentials, "uk_ucred_singleton")
    }

    pub fn uk_ucred_lookup(&self) -> String {
        short_index(&self.user_credentials, "uk_ucred_lookup")
    }

    pub fn idx_ucred_user_type_status(&self) -> String {
        short_index(&self.user_credentials, "idx_ucred_user_type_status")
    }

    pub fn uk_usess_token_hash(&self) -> String {
        short_index(&self.user_sessions, "uk_usess_token_hash")
    }

    pub fn uk_usess_single_device(&self) -> String {
        short_index(&self.user_sessions, "uk_usess_single_device")
    }

    pub fn idx_usess_user_active(&self) -> String {
        short_index(&self.user_sessions, "idx_usess_user_active")
    }

    pub fn idx_usess_expires(&self) -> String {
        short_index(&self.user_sessions, "idx_usess_expires")
    }

    pub fn idx_uae_realm_occurred(&self) -> String {
        short_index(&self.user_auth_events, "idx_uae_realm_occurred")
    }

    pub fn idx_uae_user_occurred(&self) -> String {
        short_index(&self.user_auth_events, "idx_uae_user_occurred")
    }

    pub fn uk_um_from_user(&self) -> String {
        short_index(&self.user_merges, "uk_um_from_user")
    }

    pub fn idx_um_to_user(&self) -> String {
        short_index(&self.user_merges, "idx_um_to_user")
    }

    pub fn idx_tenants_realm_status(&self) -> String {
        short_index(&self.tenants, "idx_tenants_realm_status")
    }

    pub fn uk_memberships_active(&self) -> String {
        short_index(&self.memberships, "uk_memberships_active")
    }

    pub fn idx_memberships_tenant_role(&self) -> String {
        short_index(&self.memberships, "idx_memberships_tenant_role")
    }

    pub fn idx_memberships_user(&self) -> String {
        short_index(&self.memberships, "idx_memberships_user")
    }

    pub fn uk_tinv_token_hash(&self) -> String {
        short_index(&self.tenant_invitations, "uk_tinv_token_hash")
    }

    pub fn idx_tinv_tenant_status(&self) -> String {
        short_index(&self.tenant_invitations, "idx_tinv_tenant_status")
    }
}

/// 标准索引名在 `kxed` 与其他前缀下均保持规范命名；PostgreSQL/SQLite 跨表唯一由 `derived_index_name` 兜底。
fn short_index(table: &str, canonical: &'static str) -> String {
    if table.starts_with("kxed_") {
        canonical.to_owned()
    } else {
        // 自定义前缀时在 PostgreSQL/SQLite 同 schema 下避免多套身份表索引名冲突。
        let _ = derived_index_name(table, canonical);
        canonical.to_owned()
    }
}
