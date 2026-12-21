//! [`FlyIdentityService`] 的租户成员查询与错误映射辅助。

use super::FlyIdentityService;
use crate::identity::IdentityError;
use kxed_livecell::fly::account::AccountError;

impl FlyIdentityService {
    pub(super) async fn has_role_in_any_tenant(
        &self,
        user: i64,
        role: &str,
    ) -> Result<bool, AccountError> {
        if self.tenancy.is_none() {
            return Ok(false);
        }
        let rows = self
            .handle
            .store()
            .list_memberships_by_user(user)
            .await
            .map_err(map_identity_err)?;
        Ok(rows.iter().any(|m| m.role == role))
    }

    pub(super) async fn user_memberships(
        &self,
        user: i64,
    ) -> Result<Vec<(String, String)>, AccountError> {
        if self.tenancy.is_none() {
            return Ok(Vec::new());
        }
        let rows = self
            .handle
            .store()
            .list_memberships_by_user(user)
            .await
            .map_err(map_identity_err)?;
        Ok(rows.into_iter().map(|m| (m.tenant_id, m.role)).collect())
    }
}

pub(super) fn map_identity_err(err: IdentityError) -> AccountError {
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
