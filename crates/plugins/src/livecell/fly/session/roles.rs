//! Fly 账户身份、成员读取和账户菜单显示名。

use super::FlyAccounts;
use crate::auth::AuthKind;
use crate::livecell::fly::account_error::DENIED_CODE;
use crate::livecell::fly::{FlyAdmin, account_error_of};
use kxed_core::{AppErr, StatusCode};
use kxed_livecell::fly::account::{AccountError, FlyActor, account_id};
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

    /// 应用为账户菜单登记角色显示名。键按原值匹配，不参与授权或成员写入。
    pub fn with_role_labels(
        mut self,
        labels: impl IntoIterator<Item = (impl Into<String>, Text)>,
    ) -> Self {
        self.role_labels
            .extend(labels.into_iter().map(|(key, label)| (key.into(), label)));
        self
    }

    pub(super) fn registered_role_label(&self, role: &str) -> Option<Text> {
        self.role_labels.get(role).cloned()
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
    use crate::livecell::fly::FlyAccountPlugin;
    use kxed_livecell::Text;
    use kxed_livecell::fly::PanelAccess;
    use std::sync::Arc;

    #[test]
    fn role_labels_are_app_local_and_match_the_stored_key_exactly() {
        let accounts = Arc::new(FlyAccounts::deferred("/account", "/admin").unwrap());
        for key in [
            "owner",
            "admin",
            "manager",
            "super_admin",
            "member",
            "read_only",
            "custom",
            "super-admin",
            "superadmin",
            "administrator",
            "operator",
            "editor",
            "viewer",
            "readonly",
        ] {
            for input in [key.to_owned(), key.to_ascii_uppercase(), format!(" {key} ")] {
                assert_eq!(accounts.role_label(&input), None, "{input:?}");
            }
        }
        let first = FlyAccountPlugin::new(accounts.clone())
            .with_role_labels([("lead", Text::msg("team-lead"))])
            .with_role_labels([("admin", Text::literal("调度员"))]);
        let second = FlyAccountPlugin::new(accounts.clone())
            .with_role_labels([("lead", Text::literal("领队"))]);
        assert_eq!(
            first.accounts.role_label("lead"),
            Some(Text::msg("team-lead"))
        );
        assert_eq!(
            first.accounts.role_label("admin"),
            Some(Text::literal("调度员"))
        );
        assert_eq!(
            second.accounts.role_label("lead"),
            Some(Text::literal("领队"))
        );
        assert_eq!(accounts.role_label("lead"), None);
        for key in ["Lead", " lead ", "administrator", "custom"] {
            assert_eq!(first.accounts.role_label(key), None);
        }
    }
}
