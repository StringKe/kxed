//! 管理面账户、成员与租户的页码分页：与游标翻页共用同一份筛选与排序，另数一次符合条件的总数。
//! 这三张表随用户与组织数增长但有上限，总数走与列表相同的索引条件，代价可接受。

use super::{unavailable, SeaOrmAccountService};
use crate::fly::account::{
    AccountError, AccountRecord, AccountTenant, MemberListSort, MemberRecord, TenantListSort,
    UserListSort,
};
use sea_orm::sea_query::{Expr, SelectStatement};
use sea_orm::ConnectionTrait;

impl SeaOrmAccountService {
    pub async fn list_users_page(
        &self,
        prefix: Option<&str>,
        sort: UserListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountRecord>, u64), AccountError> {
        let mut query = self.users_query(prefix, sort, None)?;
        let total = self.count(&query).await?;
        let rows = self.fetch_users(query.offset(offset).limit(limit)).await?;
        Ok((rows, total))
    }

    pub async fn list_members_in_tenant_page(
        &self,
        tenant: &str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
        let mut query = self.members_query(tenant, sort, None)?;
        let total = self.count(&query).await?;
        let rows = self
            .fetch_members(query.offset(offset).limit(limit))
            .await?;
        Ok((rows, total))
    }

    pub async fn list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
        let mut query = self.tenants_query(sort, None)?;
        let total = self.count(&query).await?;
        let rows = self
            .fetch_tenants(query.offset(offset).limit(limit))
            .await?;
        Ok((rows, total))
    }

    /// 去掉投影与排序后数同一组条件下的行数。
    async fn count(&self, query: &SelectStatement) -> Result<u64, AccountError> {
        let mut count = query.clone();
        count
            .clear_selects()
            .clear_order_by()
            .expr_as(Expr::cust("COUNT(*)"), "total");
        let row = self.db.query_one(&count).await.map_err(unavailable)?;
        let total = match row {
            Some(row) => row.try_get::<i64>("", "total").map_err(unavailable)?,
            None => 0,
        };
        u64::try_from(total).map_err(|_| AccountError::Unavailable)
    }
}
