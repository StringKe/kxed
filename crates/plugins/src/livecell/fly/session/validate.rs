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
    /// 使 `/account/*` 原生路由挂载宿主 `PanelFrame` 时，侧栏 Resource 权限判定（`viewer.can_action`）与 Livecell `/admin/*` 路由完全一致。
    pub(in crate::livecell::fly) fn enrich_viewer(
        &self,
        mut viewer: Viewer,
        identity: Option<&kxed_core::Identity>,
    ) -> Viewer {
        if !viewer.is_authenticated() {
            return viewer;
        }
        let configured_principal_type = if let Ok(installed) = self.installed() {
            if let Some(authorizer) = installed.authorizer.as_ref() {
                viewer = viewer.with_authorizer(Arc::clone(authorizer));
            }
            installed.principal_type.clone()
        } else {
            None
        };
        if let Some(identity) = identity {
            let entity_type = configured_principal_type
                .as_deref()
                .unwrap_or(identity.guard().as_str());
            if let Ok(uid) = kxed_core::auth::PrincipalUid::new(entity_type, identity.subject()) {
                viewer = viewer.with_principal(uid);
            }
            viewer =
                viewer.with_auth_context(kxed_core::auth::AuthContext::from_identity(identity));
        } else if viewer.principal().is_none() {
            if let (Some(guard), Some(subject)) = (viewer.guard(), viewer.subject()) {
                let entity_type = configured_principal_type.as_deref().unwrap_or(guard);
                if let Ok(uid) = kxed_core::auth::PrincipalUid::new(entity_type, subject) {
                    viewer = viewer.with_principal(uid);
                }
            }
            let mut auth_ctx = viewer.auth_context().clone();
            if auth_ctx.tenant.is_none() {
                auth_ctx.tenant = viewer.tenant().map(str::to_owned);
            }
            viewer = viewer.with_auth_context(auth_ctx);
        }
        viewer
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
