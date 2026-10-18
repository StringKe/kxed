use super::tables::{membership, tenant, user};
use super::{new_stamp, unavailable, user_id, SeaOrmAccountService};
use crate::account::{
    cap_tenants, is_valid_account_name, AccountError, AccountProfile, AccountTenant,
};
use kxed_livecell_sdui::Viewer;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use subtle::ConstantTimeEq;

impl SeaOrmAccountService {
    /// 每个请求与 WebSocket 帧都会走到这里：安全戳变了或成员关系被撤销，旧 session 立即失效。
    pub(super) async fn is_stamp_current(
        &self,
        viewer: &Viewer,
        stamp: &str,
    ) -> Result<bool, AccountError> {
        let Ok(id) = user_id(viewer) else {
            return Ok(false);
        };
        let Some(found) = user::Entity::find_by_id(id)
            .one(&self.db)
            .await
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        if !bool::from(found.stamp.as_bytes().ct_eq(stamp.as_bytes())) {
            return Ok(false);
        }
        match viewer.tenant() {
            Some(tenant) => Ok(self.role(id, tenant).await?.is_some()),
            None => Ok(true),
        }
    }

    /// Panel 只对已选租户且仍是其成员的 viewer 开放。
    pub(super) async fn member(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let (Ok(id), Some(tenant)) = (user_id(viewer), viewer.tenant()) else {
            return Ok(false);
        };
        Ok(self.role(id, tenant).await?.is_some())
    }

    pub(super) async fn read_profile(
        &self,
        viewer: &Viewer,
    ) -> Result<AccountProfile, AccountError> {
        let found = self.user(user_id(viewer)?).await?;
        Ok(AccountProfile {
            username: found.username,
            display_name: found.display_name,
            totp_enabled: found.totp_secret.is_some(),
        })
    }

    pub(super) async fn rename(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        let id = user_id(viewer)?;
        let display_name = display_name.trim();
        if !is_valid_account_name(display_name) {
            return Err(AccountError::InvalidName);
        }
        user::Entity::update_many()
            .col_expr(user::Column::DisplayName, Expr::val(display_name))
            .filter(user::Column::Id.eq(id))
            .exec(&self.db)
            .await
            .map(drop)
            .map_err(unavailable)
    }

    pub(super) async fn replace_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        let id = user_id(viewer)?;
        self.confirm_password(id, current).await?;
        self.write_password(id, password).await.map(drop)
    }

    /// 管理面的重置不校验当前密码；账户不存在时返回 `NotFound`，新密码不合长度要求时返回 `PasswordRejected`。
    pub async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        match self.write_password(user, password).await? {
            1 => Ok(()),
            _ => Err(AccountError::NotFound),
        }
    }

    /// 新密码与新安全戳同一条 UPDATE 写入，其他进程上的旧 session 在下一次校验时失效。返回改到的行数。
    async fn write_password(&self, id: i64, password: &str) -> Result<u64, AccountError> {
        let hash = self.passwords.hash(password).await?;
        let stamp = new_stamp().ok_or(AccountError::Unavailable)?;
        user::Entity::update_many()
            .col_expr(user::Column::PasswordHash, Expr::val(hash))
            .col_expr(user::Column::Stamp, Expr::val(stamp))
            .filter(user::Column::Id.eq(id))
            .exec(&self.db)
            .await
            .map(|updated| updated.rows_affected)
            .map_err(unavailable)
    }

    pub(super) async fn memberships(
        &self,
        viewer: &Viewer,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.membership_rows(viewer, None).await
    }

    /// 不带搜索时成员行按租户 id 排序后在库里截取，查询行数随上限而不是成员数增长；按名称搜索要读全部成员租户再筛。
    pub(super) async fn memberships_capped(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        match search {
            Some(_) => Ok(cap_tenants(self.memberships(viewer).await?, search, limit)),
            None => self.membership_rows(viewer, Some(limit)).await,
        }
    }

    async fn membership_rows(
        &self,
        viewer: &Viewer,
        limit: Option<usize>,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let id = user_id(viewer)?;
        let tenants: Vec<String> = membership::Entity::find()
            .filter(membership::Column::UserId.eq(id))
            .order_by_asc(membership::Column::TenantId)
            .limit(limit.map(|limit| limit as u64))
            .all(&self.db)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(|row| row.tenant_id)
            .collect();
        if tenants.is_empty() {
            return Ok(Vec::new());
        }
        let rows = tenant::Entity::find()
            .filter(tenant::Column::Id.is_in(tenants))
            .order_by_asc(tenant::Column::Id)
            .all(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .map(|row| AccountTenant {
                id: row.id,
                name: row.name,
            })
            .collect())
    }

    /// 先按主键查成员行，是成员才读租户名：切换确认页只核对一两个租户，不拉全部成员资格。
    pub(super) async fn membership(
        &self,
        viewer: &Viewer,
        tenant_id: &str,
    ) -> Result<Option<AccountTenant>, AccountError> {
        if self.role(user_id(viewer)?, tenant_id).await?.is_none() {
            return Ok(None);
        }
        let row = tenant::Entity::find_by_id(tenant_id.to_owned())
            .one(&self.db)
            .await
            .map_err(unavailable)?;
        Ok(row.map(|row| AccountTenant {
            id: row.id,
            name: row.name,
        }))
    }

    pub(super) async fn switch_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> Result<(), AccountError> {
        match self.role(user_id(viewer)?, tenant).await? {
            Some(_) => Ok(()),
            None => Err(AccountError::NotMember),
        }
    }
}
