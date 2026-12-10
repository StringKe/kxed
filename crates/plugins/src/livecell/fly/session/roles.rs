//! Fly 账户身份与成员读取辅助（不再承载 `TenantRoles` / `Operators` / `ManagerGuard` 独立授权体系）。

use super::FlyAccounts;
use crate::auth::AuthKind;
use crate::livecell::fly::account_error::DENIED_CODE;
use crate::livecell::fly::{account_error_of, FlyAdmin};
use kxed_core::{AppErr, StatusCode};
use kxed_livecell::fly::account::{account_id, AccountError, FlyActor};
use kxed_livecell::{Text, Viewer};

fn denied(message: &'static str) -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, message).with_code(DENIED_CODE)
}

impl FlyAccounts {
    /// 代登录者 `actor`（由 [`Self::actor_of`] 取得）写入的管理面。
    pub fn admin_for(&self, actor: FlyActor) -> Result<FlyAdmin<'_>, AppErr> {
        Ok(self.admin()?.acting(actor))
    }

    /// 可信 `viewer` 代登录者写入的管理面，等价于 `admin_for(actor_of(viewer).await?)`。
    pub async fn admin_of(&self, viewer: &Viewer) -> Result<FlyAdmin<'_>, AppErr> {
        let actor = self.actor_of(viewer).await?;
        self.admin_for(actor)
    }

    /// 可信 `viewer` 对应的调用者，交给 [`Self::admin_for`]。
    pub async fn actor_of(&self, viewer: &Viewer) -> Result<FlyActor, AppErr> {
        if viewer.subject().is_none() {
            return Err(AppErr::unauthorized());
        }
        let actor = self.account_of(viewer).map_err(account_error_of)?;
        let Some(actor) = actor else {
            return Err(denied(
                "the signed-in identity is not a Fly account of this guard",
            ));
        };
        if !self
            .has_account_scope(viewer)
            .await
            .map_err(account_error_of)?
        {
            return Err(denied(
                "the API token abilities do not cover Fly account administration",
            ));
        }
        Ok(FlyActor::trusted_unchecked(actor))
    }

    /// 当前租户里这个 viewer 的成员角色（仅作 UI 展示或业务读取，授权裁决统一走 `core::auth::Authorizer`）。
    pub async fn member_role_of(&self, viewer: &Viewer) -> Result<Option<String>, AppErr> {
        self.viewer_role(viewer).await.map_err(account_error_of)
    }

    async fn viewer_role(&self, viewer: &Viewer) -> Result<Option<String>, AccountError> {
        let user = self.account_of(viewer)?;
        if user.is_none() {
            return Ok(None);
        }
        if !self.has_account_scope(viewer).await? {
            return Ok(None);
        }
        self.role_in(user, viewer.tenant()).await
    }

    /// `AuthKind::Token` 的 `abilities` 不含 `*` 时只是收窄的 API token，不带账户范围。
    async fn has_account_scope(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let Some(session) = viewer.auth_session() else {
            return Ok(true);
        };
        let auth = &self.installed()?.auth;
        let record = auth.session(session).await.map_err(super::auth_error)?;
        let record = record.ok_or(AccountError::SignedOut)?;
        Ok(record.kind == AuthKind::Session
            || record.abilities.iter().any(|ability| ability == "*"))
    }

    /// 只认账户所属 guard 的 viewer。
    pub(super) fn account_of(&self, viewer: &Viewer) -> Result<Option<i64>, AccountError> {
        let Some(user) = viewer.subject().and_then(account_id) else {
            return Ok(None);
        };
        let own = match self.guard() {
            Some(guard) => viewer.guard() == Some(guard.as_str()),
            None => viewer.guard() == Some(self.installed()?.auth.guard().as_str()),
        };
        Ok(own.then_some(user))
    }

    pub(super) fn registered_role_label(&self, role: &str) -> Option<Text> {
        match role.trim().to_ascii_lowercase().as_str() {
            "owner" => Some(Text::literal("所有者")),
            "super_admin" | "super-admin" | "superadmin" => {
                Some(Text::msg("fly-iam-role-super-admin"))
            }
            "admin" | "administrator" => Some(Text::literal("管理员")),
            "manager" => Some(Text::literal("主管")),
            "operator" => Some(Text::literal("运维")),
            "editor" => Some(Text::literal("编辑")),
            "member" => Some(Text::msg("fly-members-label")),
            "viewer" | "readonly" | "read_only" => Some(Text::literal("只读成员")),
            _ => None,
        }
    }

    /// 预检与 start 同一个判定：核对外部登录路径与 API Token 能力目录。
    pub(in crate::livecell::fly) fn check_registration(&self) -> Result<(), String> {
        self.check_external_login()?;
        if let Some(catalog) = self.api_tokens_catalog() {
            kxed_livecell::fly::account::validate_ability_catalog(catalog)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::FlyAccounts;
    use kxed_livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant,
    };
    use kxed_livecell::fly::PanelAccess;
    use kxed_livecell::{Text, Viewer};
    use std::sync::Arc;

    struct DummyService;

    impl AccountService for DummyService {
        async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
            Err(AccountError::SignedOut)
        }
        async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
        async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
            Ok(Vec::new())
        }
        async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
    }

    #[test]
    fn common_role_keys_map_to_localized_display_labels() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        assert_eq!(accounts.role_label("owner"), Some(Text::literal("所有者")));
        assert_eq!(accounts.role_label("admin"), Some(Text::literal("管理员")));
        assert_eq!(
            accounts.role_label("super_admin"),
            Some(Text::msg("fly-iam-role-super-admin"))
        );
        assert_eq!(
            accounts.role_label("member"),
            Some(Text::msg("fly-members-label"))
        );
        assert_eq!(accounts.role_label("custom_role"), None);
    }
}
