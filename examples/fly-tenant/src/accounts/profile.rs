use super::{role, unavailable, user_id, TenantAccounts};
use crate::db;
use kxed::plugins::livecell::fly::account::{AccountError, AccountProfile, AccountTenant};
use kxed::plugins::livecell::Viewer;
use subtle::ConstantTimeEq;

const MAX_DISPLAY_NAME_CHARS: usize = 80;

impl TenantAccounts {
    /// 每个请求与 WebSocket 帧都会走到这里：安全戳变了或成员关系被撤销，旧 session 立即失效。
    pub(super) async fn valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        let Ok(user) = user_id(viewer) else {
            return Ok(false);
        };
        let row = db::one(
            &self.db,
            "SELECT stamp FROM fly_users WHERE id = ?",
            vec![user.into()],
        )
        .await
        .map_err(unavailable)?;
        let Some(row) = row else {
            return Ok(false);
        };
        let current: String = row.try_get("", "stamp").map_err(unavailable)?;
        if !bool::from(current.as_bytes().ct_eq(stamp.as_bytes())) {
            return Ok(false);
        }
        match viewer.tenant() {
            Some(tenant) => Ok(role(&self.db, user, tenant)
                .await
                .map_err(unavailable)?
                .is_some()),
            None => Ok(true),
        }
    }

    /// Panel 只对已选租户且仍是其成员的 viewer 开放。
    pub(super) async fn member(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let (Ok(user), Some(tenant)) = (user_id(viewer), viewer.tenant()) else {
            return Ok(false);
        };
        Ok(role(&self.db, user, tenant)
            .await
            .map_err(unavailable)?
            .is_some())
    }

    pub(super) async fn read_profile(
        &self,
        viewer: &Viewer,
    ) -> Result<AccountProfile, AccountError> {
        let user = user_id(viewer)?;
        let row = db::one(&self.db, "SELECT username, display_name, totp_secret IS NOT NULL AS totp FROM fly_users WHERE id = ?", vec![user.into()]).await.map_err(unavailable)?.ok_or(AccountError::Denied)?;
        let totp: i64 = row.try_get("", "totp").map_err(unavailable)?;
        Ok(AccountProfile {
            username: row.try_get("", "username").map_err(unavailable)?,
            display_name: row.try_get("", "display_name").map_err(unavailable)?,
            totp_enabled: totp != 0,
        })
    }

    pub(super) async fn rename(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        let user = user_id(viewer)?;
        let display_name = display_name.trim();
        if display_name.is_empty() || display_name.chars().count() > MAX_DISPLAY_NAME_CHARS {
            return Err(AccountError::Conflict);
        }
        db::execute(
            &self.db,
            "UPDATE fly_users SET display_name = ? WHERE id = ?",
            vec![display_name.into(), user.into()],
        )
        .await
        .map_err(unavailable)?;
        Ok(())
    }

    /// 新密码与新安全戳同一条 UPDATE 写入，其他进程上的旧 session 在下一次校验时失效。
    pub(super) async fn replace_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        let user = user_id(viewer)?;
        self.confirm_password(user, current).await?;
        let hash = self.passwords.hash(password).await?;
        let stamp = db::new_stamp().ok_or(AccountError::Unavailable)?;
        db::execute(
            &self.db,
            "UPDATE fly_users SET password_hash = ?, stamp = ? WHERE id = ?",
            vec![hash.into(), stamp.into(), user.into()],
        )
        .await
        .map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn memberships(
        &self,
        viewer: &Viewer,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let user = user_id(viewer)?;
        let rows = db::all(&self.db, "SELECT t.id, t.name FROM fly_memberships m JOIN fly_tenants t ON t.id = m.tenant_id WHERE m.user_id = ? ORDER BY t.id", vec![user.into()]).await.map_err(unavailable)?;
        rows.into_iter()
            .map(|row| {
                Ok(AccountTenant {
                    id: row.try_get("", "id").map_err(unavailable)?,
                    name: row.try_get("", "name").map_err(unavailable)?,
                })
            })
            .collect()
    }

    pub(super) async fn switch_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> Result<(), AccountError> {
        let user = user_id(viewer)?;
        match role(&self.db, user, tenant).await.map_err(unavailable)? {
            Some(_) => Ok(()),
            None => Err(AccountError::Denied),
        }
    }
}
