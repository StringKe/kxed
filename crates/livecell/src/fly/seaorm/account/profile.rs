use super::tables::{membership, tenant, user};
use super::username::{escape_like, LIKE_ESCAPE};
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, AccountCompliance, AccountError, AccountProfile, AccountTenant,
};
use crate::sdui::Viewer;
use sea_orm::sea_query::{Expr, ExprTrait, Func, LikeExpr, Query};
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use subtle::ConstantTimeEq;

impl SeaOrmAccountService {
    /// 每个请求与 WebSocket 帧都会走到这里：安全戳变了或成员关系被撤销，旧 session 立即失效。
    pub(super) async fn is_stamp_current(
        &self,
        viewer: &Viewer,
        stamp: &str,
    ) -> Result<bool, AccountError> {
        let Ok(id) = self.user_id(viewer) else {
            return Ok(false);
        };
        let Some(found) = user::Entity::find_by_id(id)
            .one(&self.db)
            .await
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        if found.disabled || !bool::from(found.stamp.as_bytes().ct_eq(stamp.as_bytes())) {
            return Ok(false);
        }
        match viewer.tenant() {
            Some(tenant) => Ok(self.find_role_in_tenant(id, tenant).await?.is_some()),
            None => Ok(true),
        }
    }

    /// Panel 只对未停用、已选租户且仍是其成员的 viewer 开放。
    pub(super) async fn member(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let (Ok(id), Some(tenant)) = (self.user_id(viewer), viewer.tenant()) else {
            return Ok(false);
        };
        let Some(found) = user::Entity::find_by_id(id)
            .one(&self.db)
            .await
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        if found.disabled {
            return Ok(false);
        }
        Ok(self.find_role_in_tenant(id, tenant).await?.is_some())
    }

    pub(super) async fn read_profile(
        &self,
        viewer: &Viewer,
    ) -> Result<AccountProfile, AccountError> {
        let found = self.active_user(self.user_id(viewer)?).await?;
        Ok(AccountProfile {
            username: found.username,
            display_name: found.display_name,
            totp_enabled: found.totp_secret.is_some(),
        })
    }

    pub(super) async fn read_compliance(
        &self,
        viewer: &Viewer,
    ) -> Result<AccountCompliance, AccountError> {
        let found = self.active_user(self.user_id(viewer)?).await?;
        Ok(AccountCompliance {
            must_change_password: found.must_change_password,
            totp_enabled: found.totp_secret.is_some(),
        })
    }

    pub(super) async fn rename(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        let id = self.user_id(viewer)?;
        self.active_user(id).await?;
        let display_name = display_name.trim();
        if !is_valid_account_name(display_name) {
            return Err(AccountError::InvalidName);
        }
        let updated = user::Entity::update_many()
            .col_expr(user::Column::DisplayName, Expr::val(display_name))
            .filter(user::Column::Id.eq(id))
            .filter(user::Column::Disabled.eq(false))
            .exec(&self.db)
            .await
            .map_err(unavailable)?;
        if updated.rows_affected == 0 {
            return Err(AccountError::Denied);
        }
        Ok(())
    }

    pub(super) async fn replace_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        let id = self.user_id(viewer)?;
        self.recheck_password(id, current).await?;
        match self.write_password(id, password, true).await? {
            1 => Ok(()),
            _ => Err(AccountError::Denied),
        }
    }

    /// 管理面的重置不校验当前密码；账户不存在时返回 `NotFound`，新密码不合长度要求时返回 `PasswordRejected`。
    pub async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        match self.write_password(user, password, false).await? {
            1 => Ok(()),
            _ => Err(AccountError::NotFound),
        }
    }

    /// 新密码与新安全戳同一条 UPDATE 写入，其他进程上的旧 session 在下一次校验时失效。返回改到的行数。
    async fn write_password(
        &self,
        id: i64,
        password: &str,
        active_only: bool,
    ) -> Result<u64, AccountError> {
        let hash = self.passwords.hash(password).await?;
        let stamp = new_stamp().ok_or(AccountError::Unavailable)?;
        let must_change = if active_only {
            false
        } else {
            self.force_password_change_on_reset
        };
        let mut update = user::Entity::update_many()
            .col_expr(user::Column::PasswordHash, Expr::val(hash))
            .col_expr(user::Column::Stamp, Expr::val(stamp))
            .col_expr(user::Column::MustChangePassword, Expr::val(must_change))
            .filter(user::Column::Id.eq(id));
        if active_only {
            update = update.filter(user::Column::Disabled.eq(false));
        }
        update
            .exec(&self.db)
            .await
            .map(|updated| updated.rows_affected)
            .map_err(unavailable)
    }

    pub(super) async fn memberships(
        &self,
        viewer: &Viewer,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.membership_rows(viewer, None, None).await
    }

    /// 搜索词与上限都在库里执行，一条查询的行数随上限而不是成员租户数增长。
    pub(super) async fn memberships_capped(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.membership_rows(viewer, search, Some(limit)).await
    }

    /// 成员租户按 id 排序，与 `cap_tenants` 同一规则：id 或名称含搜索词，两侧都转小写比较。
    /// SQLite 的 `LOWER` 只转 ASCII 字母，所以再加一路按原样输入匹配，照名称原样输入的非 ASCII 名称在 SQLite 上也能搜到。
    async fn membership_rows(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let id = self.user_id(viewer)?;
        let members = Query::select()
            .column(membership::Column::TenantId)
            .from(membership::Entity)
            .and_where(membership::Column::UserId.eq(id))
            .to_owned();
        let mut query = tenant::Entity::find().filter(tenant::Column::Id.in_subquery(members));
        if let Some(search) = search {
            let lowered_pattern = format!("%{}%", escape_like(&search.to_lowercase()));
            let exact_pattern = format!("%{}%", escape_like(search));
            let contains = |column: tenant::Column| {
                let lowered = Expr::from(Func::lower(Expr::col(column.as_column_ref())));
                let by_lowered =
                    lowered.like(LikeExpr::new(lowered_pattern.clone()).escape(LIKE_ESCAPE));
                let by_exact = Expr::col(column.as_column_ref())
                    .like(LikeExpr::new(exact_pattern.clone()).escape(LIKE_ESCAPE));
                Condition::any().add(by_lowered).add(by_exact)
            };
            let matched = Condition::any()
                .add(contains(tenant::Column::Id))
                .add(contains(tenant::Column::Name));
            query = query.filter(matched);
        }
        let rows = query
            .order_by_asc(tenant::Column::Id)
            .limit(limit.map(|limit| limit as u64))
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
        if self
            .find_role_in_tenant(self.user_id(viewer)?, tenant_id)
            .await?
            .is_none()
        {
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
        let id = self.user_id(viewer)?;
        self.active_user(id).await?;
        match self.find_role_in_tenant(id, tenant).await? {
            Some(_) => Ok(()),
            None => Err(AccountError::NotMember),
        }
    }
}
