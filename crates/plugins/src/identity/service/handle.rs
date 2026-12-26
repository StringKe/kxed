//! 共享句柄 [`IdentityHandle`]、账号概况查询与内部安全流水辅助。

use super::{BLIND_INDEX_DOMAIN_ERASED, IdentityService};
use crate::identity::compat::UtcTimestamp;
use crate::identity::config::SessionPolicy;
use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, CredentialStatus, CredentialType, IdentityStatus, IdentityType, User,
};
use crate::identity::normalize::mask_identifier;
use crate::identity::store::{PageResult, UserSortBy};
use crate::identity::types::UserAccountSummary;
use std::sync::Arc;

/// 可克隆的共享 [`IdentityService`] 句柄，注册于 `AppState` 供路由、中间件、Fly 与业务 handler 复用。
#[derive(Clone)]
pub struct IdentityHandle(Arc<IdentityService>);

impl IdentityHandle {
    pub fn new(service: IdentityService) -> Self {
        Self(Arc::new(service))
    }

    pub fn from_arc(service: Arc<IdentityService>) -> Self {
        Self(service)
    }

    pub fn service(&self) -> &IdentityService {
        &self.0
    }

    pub fn as_arc(&self) -> Arc<IdentityService> {
        Arc::clone(&self.0)
    }
}

impl std::ops::Deref for IdentityHandle {
    type Target = IdentityService;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl IdentityService {
    /// 获取某 Realm 当前生效的会话策略（Realm 专属配置优先于全局策略）。
    pub fn session_policy_for_realm(&self, realm_id: &str) -> SessionPolicy {
        self.config
            .policy
            .realms
            .get(realm_id)
            .and_then(|r| r.sessions.clone())
            .unwrap_or_else(|| self.config.policy.sessions.clone())
    }

    /// 汇总主体身份、密码、TOTP、Passkey 与提现 PIN 状态。
    pub async fn account_summary(&self, user_id: i64) -> Result<UserAccountSummary, IdentityError> {
        crate::identity::turn_cache::load_account_summary(&self.store, user_id, || async {
            let user = crate::identity::turn_cache::load_user(&self.store, user_id)
                .await?
                .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
            let identities = self
                .store
                .list_identities_by_user(user_id, Some(IdentityStatus::Active))
                .await?;
            let creds = self
                .store
                .list_credentials_by_user(user_id, None, Some(CredentialStatus::Active))
                .await?;
            let pwd = creds
                .iter()
                .find(|c| c.credential_type == CredentialType::Password);
            let totp_enabled = creds
                .iter()
                .any(|c| c.credential_type == CredentialType::Totp);
            let passkey_count = creds
                .iter()
                .filter(|c| c.credential_type == CredentialType::Passkey)
                .count();
            let withdrawal_pin_enabled = creds
                .iter()
                .any(|c| c.credential_type == CredentialType::WithdrawalPin);
            Ok(UserAccountSummary {
                user,
                identities,
                has_password: pwd.is_some(),
                is_must_rotate_password: pwd.is_some_and(|c| c.is_must_rotate),
                totp_enabled,
                passkey_count,
                withdrawal_pin_enabled,
            })
        })
        .await
    }

    /// 分页列举用户（供后台管理页与 CLI 使用）。
    pub async fn list_users(
        &self,
        realm_id: Option<&str>,
        identifier_prefix: Option<&str>,
        sort: UserSortBy,
        offset: u64,
        limit: u64,
    ) -> Result<PageResult<User>, IdentityError> {
        self.store
            .list_users(realm_id, identifier_prefix, sort, offset, limit)
            .await
    }

    /// 记录不可变认证安全流水（当启用 `auth_events` 表时落库，不中断主流程）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn record_auth_event(
        &self,
        realm_id: &str,
        user_id: Option<i64>,
        session_id: Option<i64>,
        event_type: &str,
        identity_type: Option<&IdentityType>,
        identifier_raw: Option<&str>,
        failure_reason: Option<&str>,
        client_ip: Option<&str>,
        user_agent: Option<&str>,
    ) {
        if !self.config.enable_auth_events_table {
            return;
        }
        let now = UtcTimestamp::now();
        let masked = match (identity_type, identifier_raw) {
            (Some(t), Some(v)) => Some(mask_identifier(t, v)),
            _ => None,
        };
        let record = AuthEventRecord {
            id: kxed_utils::id::next_id_i64(),
            realm_id: realm_id.to_owned(),
            user_id,
            session_id,
            event_type: event_type.to_owned(),
            identity_type: identity_type.map(IdentityType::as_db_str),
            identifier_masked: masked,
            failure_reason: failure_reason.map(str::to_owned),
            client_ip: client_ip.map(str::to_owned),
            user_agent: user_agent.map(|ua| ua.chars().take(256).collect()),
            device_fp: None,
            occurred_at: now,
            created_at: now,
        };
        if let Err(err) = self.store.append_auth_event(record).await {
            tracing::warn!(error = %err, event_type, "failed to append identity auth event");
        }
    }

    pub(crate) fn compute_erased_hash(
        &self,
        scope_key: &str,
        identity_type: &IdentityType,
        identifier_key: &str,
    ) -> String {
        let type_str = identity_type.as_db_str();
        self.blind_index.read().compute(
            BLIND_INDEX_DOMAIN_ERASED,
            &[scope_key, &type_str, identifier_key],
        )
    }

    pub(crate) fn candidate_erased_hashes(
        &self,
        scope_key: &str,
        identity_type: &IdentityType,
        identifier_key: &str,
    ) -> Vec<String> {
        let type_str = identity_type.as_db_str();
        self.blind_index.read().candidates(
            BLIND_INDEX_DOMAIN_ERASED,
            &[scope_key, &type_str, identifier_key],
        )
    }
}
