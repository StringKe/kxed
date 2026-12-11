use super::FlyAccounts;
use crate::auth::{AuthError, AuthKind, AuthSessionValidator, StoredAuthSession, UnavailableCause};
use crate::livecell::fly::{account_error_of, FlySsoConfig};
use crate::session::Session;
use kxed_core::AppErr;
use kxed_livecell::fly::account::AccountError;
use kxed_livecell::Viewer;
use std::sync::Arc;

impl FlyAccounts {
    /// 为 `FlyAccounts` 认证产出的 `Viewer` 挂载 `Authorizer`、`PrincipalUid` 与 `AuthContext`，
    /// 复用统一 `viewer_grants::enrich_viewer_with`，确保 `/account/*` 与 Livecell `/admin/*` 判定完全一致。
    pub(in crate::livecell::fly) fn enrich_viewer(
        &self,
        viewer: Viewer,
        identity: Option<&kxed_core::Identity>,
    ) -> Viewer {
        let (fallback_authorizer, configured_principal_type) = match self.installed() {
            Ok(installed) => (
                installed.authorizer.as_ref().map(Arc::clone),
                installed.principal_type.clone(),
            ),
            Err(_) => (None, None),
        };
        crate::livecell::viewer_grants::enrich_viewer_with(
            viewer,
            identity,
            fallback_authorizer,
            configured_principal_type.as_deref(),
        )
    }

    pub(in crate::livecell::fly) async fn current(
        &self,
        session: &Session,
    ) -> Result<Option<Viewer>, AccountError> {
        Ok(self
            .installed()?
            .auth
            .authenticate_session(session)
            .await
            .map_err(auth_error)?
            .as_ref()
            .map(|identity| {
                self.enrich_viewer(
                    crate::livecell::assembly::viewer(Some(identity)),
                    Some(identity),
                )
            }))
    }

    pub(in crate::livecell::fly) fn effective_sso(&self) -> FlySsoConfig {
        self.installed()
            .map(|state| state.sso.clone())
            .unwrap_or_default()
    }

    pub async fn is_session_valid(&self, viewer: &Viewer) -> Result<bool, AppErr> {
        self.session_matches(viewer).await.map_err(account_error_of)
    }

    pub(super) async fn session_matches(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let installed = self.installed()?;
        if let Some(session) = viewer.auth_session() {
            let auth = &installed.auth;
            if viewer.guard() != Some(auth.guard().as_str()) {
                return Ok(false);
            }
            let record = if installed.cookie_session_backend {
                auth.session_in_store(session).await.map_err(auth_error)?
            } else {
                auth.session(session).await.map_err(auth_error)?
            };
            let Some(record) = record else {
                return Ok(false);
            };
            // Viewer 不带 token 的 abilities 上限，Panel 只认浏览器 session 记录；`actor_of` 与 `member_role_of` 另读记录核对。
            return Ok(record.kind == AuthKind::Session
                && viewer.subject() == Some(record.subject.as_str())
                && viewer.tenant() == record.tenant.as_deref());
        }
        let Some(rt) = installed.stateless_sso.as_ref() else {
            return Ok(false);
        };
        if viewer.guard() != Some(rt.guard().as_str()) {
            return Ok(false);
        }
        let Some(subject) = viewer.subject() else {
            return Ok(false);
        };
        Ok(rt.is_claims_valid(subject, viewer.tenant()).await)
    }
}

impl AuthSessionValidator for FlyAccounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        let Some(stamp) = &session.principal.security_stamp else {
            return Ok(false);
        };
        if self
            .installed()
            .ok()
            .is_some_and(|installed| installed.spoke_shared_store)
        {
            return Ok(true);
        }
        let viewer = crate::livecell::assembly::viewer(Some(&session.identity()?));
        let unavailable = |error: AccountError| {
            AuthError::unavailable_detailed(UnavailableCause::ValidatorFailed, error)
        };
        self.service()
            .map_err(unavailable)?
            .is_session_valid(&viewer, stamp)
            .await
            .map_err(unavailable)
    }
}

/// 认证层的 `Unauthorized` 是已签发的记录或身份不再成立；登录与挑战页签发记录时的 `Unauthorized` 由 `establish` 映射成凭据错误。
pub(in crate::livecell::fly) fn auth_error(error: AuthError) -> AccountError {
    match error {
        AuthError::Unauthorized => AccountError::SignedOut,
        AuthError::Invalid => AccountError::Denied,
        AuthError::Capacity => AccountError::RateLimited,
        AuthError::Unavailable => AccountError::Unavailable,
    }
}
