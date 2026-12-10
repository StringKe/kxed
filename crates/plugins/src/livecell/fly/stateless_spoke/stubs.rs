use crate::auth::{AuthAudit, AuthError, AuthStore, LoginPolicy, RevokeScope, StoredAuthSession};
use kxed_livecell::fly::account::{AccountError, AccountProfile, AccountService, AccountTenant};
use kxed_livecell::Viewer;

/// 无状态 Spoke 认证存储：无进程内状态，仅承接只读探测，真实身份完全由 `StatelessSsoRuntime` AEAD Cookie 验签提供。
#[derive(Clone, Copy)]
pub(super) struct StatelessAuthStore;

impl AuthStore for StatelessAuthStore {
    async fn health(&self) -> Result<(), AuthError> {
        Ok(())
    }
    async fn issue(
        &self,
        _: StoredAuthSession,
        _: LoginPolicy,
        _: usize,
        _: &AuthAudit,
    ) -> Result<(), AuthError> {
        Err(AuthError::Invalid)
    }
    async fn replace(
        &self,
        _: &str,
        _: StoredAuthSession,
        _: &AuthAudit,
    ) -> Result<bool, AuthError> {
        Ok(false)
    }
    async fn rebind(&self, _: &str, _: &str, _: &str, _: i64) -> Result<bool, AuthError> {
        Ok(false)
    }
    async fn load(&self, _: &str, _: i64, _: bool) -> Result<Option<StoredAuthSession>, AuthError> {
        Ok(None)
    }
    async fn list(&self, _: &str, _: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        Ok(Vec::new())
    }
    async fn revoke(&self, _: &str, _: RevokeScope, _: &AuthAudit) -> Result<u64, AuthError> {
        Ok(0)
    }
    async fn prune(&self, _: i64, _: usize) -> Result<u64, AuthError> {
        Ok(0)
    }
}

/// 无库 Spoke 只读账户服务：本地登录与写操作全部拒绝，资料与权限由 `StatelessSsoClaims` + `MeshIamSpoke` 提供。
#[derive(Clone, Copy)]
pub(super) struct StatelessSpokeService;

impl AccountService for StatelessSpokeService {
    async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(false)
    }
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(false)
    }
    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        let subject = viewer.subject().ok_or(AccountError::SignedOut)?;
        Ok(AccountProfile::with_identifier(subject, subject, false))
    }
    async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(viewer
            .tenant()
            .map(|id| AccountTenant {
                id: id.to_owned(),
                name: id.to_owned(),
            })
            .into_iter()
            .collect())
    }
    async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
}
