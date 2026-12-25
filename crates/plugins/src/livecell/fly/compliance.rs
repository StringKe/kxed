//! 企业后台账号合规基线：强制首次改密门禁、强制绑定 TOTP 门禁、种子超管与最后有效运维防误停用/删除保护。

use super::FlyAccounts;
use super::config::RequireTotpPolicy;
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::AccountError;

impl FlyAccounts {
    /// 若当前已登录账户尚未满足合规要求，返回必须先前往处理的独立合规页地址（`password/setup` 或 `totp/setup`）。
    /// 无状态 SSO / 共享会话无本地账户表子站不阻断。
    pub async fn pending_compliance_redirect(
        &self,
        viewer: &Viewer,
    ) -> Result<Option<String>, AccountError> {
        if !viewer.is_authenticated() {
            return Ok(None);
        }
        let installed = self.installed()?;
        if viewer.auth_session().is_none() && installed.stateless_sso.is_some() {
            return Ok(None);
        }
        let Ok(service) = self.service() else {
            return Ok(None);
        };
        let state = match service.compliance_state(viewer).await {
            Ok(state) => state,
            Err(AccountError::NotFound | AccountError::Denied) => return Ok(None),
            Err(error) => return Err(error),
        };
        if state.must_change_password {
            return Ok(Some(self.path("password/setup")));
        }
        if !state.totp_enabled
            && (self
                .totp_required_for(viewer, &installed.config.require_totp)
                .await?
                || service.requires_totp_enrollment(viewer).await?)
        {
            return Ok(Some(self.path("totp/setup")));
        }
        Ok(None)
    }

    /// 判断当前已登录账户是否受 `require_totp` 或账户服务侧强制 MFA 策略约束。
    pub(in crate::livecell::fly) async fn is_totp_required(
        &self,
        viewer: &Viewer,
    ) -> Result<bool, AccountError> {
        let installed = self.installed()?;
        if self
            .totp_required_for(viewer, &installed.config.require_totp)
            .await?
        {
            return Ok(true);
        }
        let Ok(service) = self.service() else {
            return Ok(false);
        };
        service.requires_totp_enrollment(viewer).await
    }

    async fn totp_required_for(
        &self,
        viewer: &Viewer,
        policy: &RequireTotpPolicy,
    ) -> Result<bool, AccountError> {
        match policy {
            RequireTotpPolicy::Off => Ok(false),
            RequireTotpPolicy::All => Ok(true),
            RequireTotpPolicy::Roles(roles) => {
                if roles.is_empty() {
                    return Ok(false);
                }
                let role = self
                    .role_of_subject(viewer.subject(), viewer.tenant())
                    .await?;
                Ok(role.is_some_and(|owned| roles.iter().any(|target| target == &owned)))
            }
        }
    }

    /// 判断用户名是否命中 `fly.accounts.protected_usernames`（忽略首尾空白与大小写）。
    pub fn is_protected_username(&self, username: &str) -> bool {
        let Ok(installed) = self.installed() else {
            return false;
        };
        let target = username.trim().to_ascii_lowercase();
        installed
            .config
            .protected_usernames
            .iter()
            .any(|name| name.trim().to_ascii_lowercase() == target)
    }

    /// 禁止停用或删除 `protected_usernames` 指定的账户。
    pub(super) async fn check_not_protected(&self, user_id: i64) -> Result<(), AccountError> {
        let service = self.service()?;
        let Some(admin) = service.admin_ref() else {
            return Ok(());
        };
        let Some(account) = admin.find_by_id(user_id).await? else {
            return Ok(());
        };
        if self.is_protected_username(&account.identifier) {
            return Err(AccountError::ProtectedAccount);
        }
        Ok(())
    }
}
