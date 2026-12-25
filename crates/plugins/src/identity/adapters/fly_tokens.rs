//! Fly 个人 API Token 服务适配器（[`IdentityApiTokenService`]）与 Fly 账号错误/资料映射。

use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{
    ApiKeyMeta, CredentialStatus, CredentialType, IdentityType, User, UserIdentity,
};
use crate::identity::normalize::normalize_identifier;
use crate::identity::service::IdentityHandle;
use crate::identity::types::IssueApiKeyRequest;
use kxed_core::ExposeSecret;
use kxed_livecell::fly::account::{
    AbilityOption, AccountError, AccountIdentifier, ApiTokenError, ApiTokenService,
    ApiTokenSummary, GuardBinding, IssueApiTokenRequest, IssuedApiToken, MAX_API_TOKEN_DAYS,
    validate_issue_request,
};
use kxed_livecell::sdui::Viewer;
use std::sync::Arc;
use std::time::Duration;

/// 基于统一身份内核 API Key 的 Fly 个人 API Token 服务实现。
#[derive(Clone)]
pub struct IdentityApiTokenService {
    handle: IdentityHandle,
    guard: Arc<GuardBinding>,
    catalog: Vec<AbilityOption>,
    paused_reason: Option<String>,
}

impl IdentityApiTokenService {
    pub fn new(handle: IdentityHandle) -> Self {
        Self {
            handle,
            guard: Arc::new(GuardBinding::default()),
            catalog: Vec::new(),
            paused_reason: None,
        }
    }

    #[must_use]
    pub fn with_ability_catalog(mut self, catalog: Vec<AbilityOption>) -> Self {
        self.catalog = catalog;
        self
    }

    #[must_use]
    pub fn with_paused_reason(mut self, reason: impl Into<String>) -> Self {
        self.paused_reason = Some(reason.into());
        self
    }
}

impl ApiTokenService for IdentityApiTokenService {
    async fn list(&self, viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        let user_id = self
            .guard
            .account_id_of(viewer)
            .map_err(|_| ApiTokenError::Denied)?;
        let rows = self
            .handle
            .store()
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::ApiKey),
                Some(CredentialStatus::Active),
            )
            .await
            .map_err(map_identity_to_token_err)?;
        Ok(rows
            .into_iter()
            .map(|cred| {
                let meta: ApiKeyMeta = cred
                    .public_data_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_default();
                ApiTokenSummary {
                    id: cred.id.to_string(),
                    name: cred.label.unwrap_or_default(),
                    abilities: meta.abilities,
                    created_at: cred.created_at.as_unix_secs(),
                    last_used_at: cred.last_used_at.map(|t| t.as_unix_secs()),
                    expires_at: cred.expires_at.map(|t| t.as_unix_secs()).unwrap_or(0),
                }
            })
            .collect())
    }

    async fn issue(
        &self,
        viewer: &Viewer,
        request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        if viewer.impersonator().is_some() {
            return Err(ApiTokenError::ImpersonationForbidden);
        }
        if self.token_issuance_paused_reason().is_some() {
            return Err(ApiTokenError::IssuancePaused);
        }
        validate_issue_request(&request, &self.catalog, self.max_expiry_days())?;
        let user_id = self
            .guard
            .account_id_of(viewer)
            .map_err(|_| ApiTokenError::Denied)?;
        let abilities = if request.abilities.is_empty() {
            vec!["*".to_owned()]
        } else {
            request.abilities
        };
        let actor = AuditActorStamp::new(Some(user_id), Some("employee"));
        let issued = self
            .handle
            .issue_api_key(IssueApiKeyRequest {
                user_id,
                label: request.name.clone(),
                abilities: abilities.clone(),
                tenant_id: viewer.tenant().map(str::to_owned),
                ttl: Duration::from_secs(u64::from(request.expires_in_days) * 86_400),
                allowed_cidrs: Vec::new(),
                rate_limit_per_min: None,
                on_behalf_of_allowed: false,
                actor,
            })
            .await
            .map_err(map_identity_to_token_err)?;
        Ok(IssuedApiToken {
            summary: ApiTokenSummary {
                id: issued.credential.id.to_string(),
                name: request.name,
                abilities,
                created_at: issued.credential.created_at.as_unix_secs(),
                last_used_at: None,
                expires_at: issued
                    .credential
                    .expires_at
                    .map(|t| t.as_unix_secs())
                    .unwrap_or(0),
            },
            plain_token: issued.raw_token.expose_secret().to_owned(),
        })
    }

    async fn revoke(&self, viewer: &Viewer, token_id: &str) -> Result<(), ApiTokenError> {
        let user_id = self
            .guard
            .account_id_of(viewer)
            .map_err(|_| ApiTokenError::Denied)?;
        let cred_id = token_id
            .trim()
            .parse::<i64>()
            .map_err(|_| ApiTokenError::NotFound)?;
        let actor = AuditActorStamp::new(Some(user_id), Some("employee"));
        let revoked = self
            .handle
            .revoke_api_key(user_id, cred_id, &actor)
            .await
            .map_err(map_identity_to_token_err)?;
        if revoked {
            Ok(())
        } else {
            Err(ApiTokenError::NotFound)
        }
    }

    fn max_expiry_days(&self) -> u32 {
        self.handle
            .policy()
            .credentials
            .api_key
            .max_ttl_days
            .min(u64::from(MAX_API_TOKEN_DAYS)) as u32
    }

    fn token_issuance_paused_reason(&self) -> Option<&str> {
        if let Some(ref reason) = self.paused_reason {
            return Some(reason.as_str());
        }
        let runtime_paused = self.handle.runtime_overrides().api_key_issuance_paused;
        let is_paused =
            runtime_paused.unwrap_or(self.handle.policy().credentials.api_key.issuance_paused);
        is_paused.then_some("")
    }
}

pub(super) fn extract_profile_fields(
    user: &User,
    identities: &[UserIdentity],
) -> (String, String, Vec<AccountIdentifier>) {
    let primary_row = identities
        .iter()
        .find(|row| row.is_primary)
        .or_else(|| identities.first());
    let primary = primary_row
        .and_then(|row| row.identifier_raw.clone())
        .unwrap_or_else(|| user.public_id.clone());
    let display_name = primary_row
        .and_then(|row| row.meta_json.as_deref())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| v.get("display_name")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| primary.clone());
    let list = identities
        .iter()
        .filter_map(|row| {
            row.identifier_raw
                .as_ref()
                .map(|val| AccountIdentifier::new(row.identity_type.as_db_str(), val.clone()))
        })
        .collect();
    (primary, display_name, list)
}

pub(super) fn map_identity_to_account_err(err: IdentityError) -> AccountError {
    match err {
        IdentityError::Unauthenticated(_) | IdentityError::AuthenticationExpired => {
            AccountError::InvalidCredentials
        }
        IdentityError::AuthenticationUnavailable(_) => AccountError::Unavailable,
        IdentityError::Forbidden(_) | IdentityError::FeatureDisabled(_) => AccountError::Denied,
        IdentityError::NotFound(_) => AccountError::NotFound,
        IdentityError::IdentityAlreadyBound | IdentityError::IdentityRetired => {
            AccountError::UsernameTaken
        }
        IdentityError::PasswordPolicyViolation { .. } => AccountError::PasswordRejected,
        IdentityError::InvalidInput { .. } => AccountError::InvalidName,
        IdentityError::RateLimited { .. } => AccountError::RateLimited,
        IdentityError::LastManagerProtected => AccountError::LastManager,
        IdentityError::Conflict(_)
        | IdentityError::AccountErasedRecently { .. }
        | IdentityError::ReopenRequired
        | IdentityError::LastIdentityCannotUnbind => AccountError::Conflict,
        _ => AccountError::Unavailable,
    }
}

fn map_identity_to_token_err(err: IdentityError) -> ApiTokenError {
    match err {
        IdentityError::AuthenticationUnavailable(_) => ApiTokenError::Unavailable,
        IdentityError::FeatureDisabled(_) => ApiTokenError::IssuancePaused,
        IdentityError::Conflict(_) => ApiTokenError::LimitReached,
        IdentityError::InvalidInput { .. } => ApiTokenError::InvalidAbilities,
        IdentityError::NotFound(_) => ApiTokenError::NotFound,
        IdentityError::Unauthenticated(_) | IdentityError::AuthenticationExpired => {
            ApiTokenError::SignedOut
        }
        _ => ApiTokenError::Denied,
    }
}

pub(super) fn normalize_username_for_lookup(raw: &str) -> Result<String, AccountError> {
    normalize_identifier(&IdentityType::Username, raw)
        .map(|n| n.key)
        .map_err(|_| AccountError::InvalidName)
}
