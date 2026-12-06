//! 企业后台账号合规基线：强制首次改密门禁、强制绑定 TOTP 门禁、种子超管与最后有效运维防误停用/删除保护。

use super::config::RequireTotpPolicy;
use super::FlyAccounts;
use kxed_livecell::fly::account::AccountError;
use kxed_livecell::Viewer;

impl FlyAccounts {
    /// 若当前已登录账户尚未满足合规要求，返回必须先前往处理的账户中心地址（`?required=password` 或 `?required=totp`）。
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
            return Ok(Some(format!("{}?required=password", self.path("profile"))));
        }
        if !state.totp_enabled
            && self
                .totp_required_for(viewer, &installed.config.require_totp)
                .await?
        {
            return Ok(Some(format!("{}?required=totp", self.path("profile"))));
        }
        Ok(None)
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
                if roles.iter().any(|role| viewer.has_role(role)) {
                    return Ok(true);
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

    /// 停用或删除目标账户前的防误操作守卫：
    /// 1. 命中 `protected_usernames` 的种子超管账户返回 `AccountError::ProtectedAccount`；
    /// 2. 若已登记 `with_operators`，禁止停用或删除运维租户中最后一个启用中的运维账户。
    pub(super) async fn check_not_protected(&self, user_id: i64) -> Result<(), AccountError> {
        let service = self.service()?;
        let Some(admin) = service.admin_ref() else {
            return Ok(());
        };
        let Some(account) = admin.find_by_id(user_id).await? else {
            return Ok(());
        };
        if self.is_protected_username(&account.username) {
            return Err(AccountError::ProtectedAccount);
        }
        if let Some(operators) = self.operators() {
            let role = admin
                .find_role_in_tenant(user_id, operators.tenant.as_str())
                .await?;
            let is_operator = role.is_some_and(|r| operators.roles.contains(&r));
            if is_operator && !account.disabled {
                let members = admin
                    .list_members_in_tenant(operators.tenant.as_str(), None, 256)
                    .await?;
                let other_active = members.iter().any(|m| {
                    m.account.id != user_id
                        && !m.account.disabled
                        && operators.roles.contains(&m.role)
                });
                if !other_active {
                    return Err(AccountError::ProtectedAccount);
                }
            }
        }
        Ok(())
    }
}
