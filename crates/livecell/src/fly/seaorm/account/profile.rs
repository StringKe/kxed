use super::tables::{decode_row, MembershipCol, TenantCol, TenantRow, UserCol};
use super::username::{escape_like, LIKE_ESCAPE};
use super::{new_stamp, unavailable, SeaOrmAccountService};
use crate::fly::account::{
    is_valid_account_name, AccountCompliance, AccountError, AccountProfile, AccountTenant,
    SecurityStamp,
};
use crate::sdui::Viewer;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Func, LikeExpr, Order, Query};
use sea_orm::ConnectionTrait;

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
        let Some(found) = self.find_user_row(id).await? else {
            return Ok(false);
        };
        if found.disabled || !SecurityStamp::matches(&found.stamp, stamp) {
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
        let Some(found) = self.find_user_row(id).await? else {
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
        Ok(AccountProfile::with_identifier(
            found.username,
            found.display_name,
            found.totp_secret.is_some(),
        ))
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
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::DisplayName, display_name)
            .and_where(Expr::col(UserCol::Id).eq(id))
            .and_where(Expr::col(UserCol::Disabled).eq(false));
        let updated = self.db.execute(&update).await.map_err(unavailable)?;
        if updated.rows_affected() == 0 {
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
        match self.write_password(id, password, true, false).await? {
            1 => Ok(()),
            _ => Err(AccountError::Denied),
        }
    }

    pub(super) async fn complete_forced_password(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<(), AccountError> {
        let id = self.user_id(viewer)?;
        let found = self.active_user(id).await?;
        if !found.must_change_password {
            return Err(AccountError::Denied);
        }
        match self.write_password(id, password, true, true).await? {
            1 => Ok(()),
            _ => Err(AccountError::Denied),
        }
    }

    pub async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        match self.write_password(user, password, false, false).await? {
            1 => Ok(()),
            _ => Err(AccountError::NotFound),
        }
    }

    async fn write_password(
        &self,
        id: i64,
        password: &str,
        active_only: bool,
        require_must_change: bool,
    ) -> Result<u64, AccountError> {
        let hash = self.passwords.hash(password).await?;
        let stamp = new_stamp()?;
        let must_change = if active_only {
            false
        } else {
            self.force_password_change_on_reset
        };
        let mut update = Query::update();
        update
            .table(self.tables.users_iden())
            .value(UserCol::PasswordHash, hash)
            .value(UserCol::Stamp, stamp)
            .value(UserCol::MustChangePassword, must_change)
            .and_where(Expr::col(UserCol::Id).eq(id));
        if active_only {
            update.and_where(Expr::col(UserCol::Disabled).eq(false));
        }
        if require_must_change {
            update.and_where(Expr::col(UserCol::MustChangePassword).eq(true));
        }
        self.db
            .execute(&update)
            .await
            .map(|updated| updated.rows_affected())
            .map_err(unavailable)
    }

    pub(super) async fn memberships(
        &self,
        viewer: &Viewer,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.membership_rows(viewer, None, None).await
    }

    pub(super) async fn memberships_capped(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.membership_rows(viewer, search, Some(limit)).await
    }

    async fn membership_rows(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let id = self.user_id(viewer)?;
        let members = Query::select()
            .column(MembershipCol::TenantId)
            .from(self.tables.memberships_iden())
            .and_where(Expr::col(MembershipCol::UserId).eq(id))
            .to_owned();
        let mut query = Query::select();
        query
            .columns([TenantCol::Id, TenantCol::Name])
            .from(self.tables.tenants_iden())
            .and_where(Expr::col(TenantCol::Id).in_subquery(members));
        if let Some(search) = search {
            let lowered_pattern = format!("%{}%", escape_like(&search.to_lowercase()));
            let exact_pattern = format!("%{}%", escape_like(search));
            let contains = |column: TenantCol| {
                let lowered = Expr::from(Func::lower(Expr::col(column)));
                let by_lowered =
                    lowered.like(LikeExpr::new(lowered_pattern.clone()).escape(LIKE_ESCAPE));
                let by_exact = Expr::col(column)
                    .like(LikeExpr::new(exact_pattern.clone()).escape(LIKE_ESCAPE));
                Cond::any().add(by_lowered).add(by_exact)
            };
            query.cond_where(
                Cond::any()
                    .add(contains(TenantCol::Id))
                    .add(contains(TenantCol::Name)),
            );
        }
        query.order_by(TenantCol::Id, Order::Asc);
        if let Some(limit) = limit {
            query.limit(limit as u64);
        }
        let rows: Vec<TenantRow> = self
            .db
            .query_all(&query)
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(decode_row)
            .collect::<Result<_, _>>()
            .map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .map(|row| AccountTenant {
                id: row.id,
                name: row.name,
            })
            .collect())
    }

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
        self.find_tenant(tenant_id).await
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
