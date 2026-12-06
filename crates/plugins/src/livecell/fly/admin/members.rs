use super::FlyAdmin;
use kxed_core::AppErr;
use kxed_livecell::fly::account::{
    AccountLifecycleEvent, AccountTenant, MemberRecord, DEFAULT_TENANT, DEFAULT_TENANT_NAME,
};

impl FlyAdmin<'_> {
    /// 幂等确保默认组织（`"default"`）存在，返回是否新建。
    pub async fn ensure_default_tenant(&self) -> Result<bool, AppErr> {
        self.create_tenant(DEFAULT_TENANT, DEFAULT_TENANT_NAME)
            .await
    }

    /// 按租户 id 升序列出租户，至多 `limit` 个；下一页把上一页最后一个 id 传回 `after`。
    pub async fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AppErr> {
        let listed = self.admin.list_tenants(after, limit).await;
        listed.map_err(|error| self.failure(error))
    }

    /// 单组织默认入口：列出默认组织（`"default"`）的成员与角色。
    pub async fn list_members(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AppErr> {
        self.list_members_in_tenant(DEFAULT_TENANT, after, limit)
            .await
    }

    /// 按账户 id 升序列出租户的成员与角色，至多 `limit` 个；租户不存在时是空表，要报 404 先调 [`Self::require_tenant`]。
    pub async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AppErr> {
        let listed = self
            .admin
            .list_members_in_tenant(tenant, after, limit)
            .await;
        listed.map_err(|error| self.failure(error))
    }

    /// 单组织默认入口：向默认组织（`"default"`）加入成员。
    pub async fn add_member(&self, user: i64, role: &str) -> Result<bool, AppErr> {
        self.add_member_in_tenant(user, DEFAULT_TENANT, role).await
    }

    /// 返回是否新加了成员关系：已存在时保留原角色并返回 `false`；用 [`Self::find_role_in_tenant`] 回读生效的角色，改角色用 [`Self::update_member_in_tenant`]。
    pub async fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AppErr> {
        self.check_role(tenant, role)?;
        self.check_grant(tenant, role).await?;
        let added = self.admin.add_member_in_tenant(user, tenant, role).await;
        let added = added.map_err(|error| self.failure(error))?;
        if added {
            self.record("member.add", Some(user), Some(tenant), Some(role));
        }
        Ok(added)
    }

    /// 单组织默认入口：修改默认组织（`"default"`）成员的角色。
    pub async fn update_member(&self, user: i64, role: &str) -> Result<(), AppErr> {
        self.update_member_in_tenant(user, DEFAULT_TENANT, role)
            .await
    }

    /// 改成员角色，见 `AccountAdmin::update_member_in_tenant`。
    pub async fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AppErr> {
        self.check_role(tenant, role)?;
        let guard = self.member_guard(tenant)?;
        self.admin
            .update_member_in_tenant(user, tenant, role, guard)
            .await
            .map_err(|e| self.failure(e))?;
        self.emit(AccountLifecycleEvent::MemberRoleChanged {
            user_id: user,
            tenant_id: tenant.to_owned(),
            role: role.to_owned(),
        })
        .await;
        self.record("member.update", Some(user), Some(tenant), Some(role));
        Ok(())
    }

    /// 单组织默认入口：从默认组织（`"default"`）移出成员。
    pub async fn remove_member(&self, user: i64) -> Result<(), AppErr> {
        self.remove_member_in_tenant(user, DEFAULT_TENANT).await
    }

    /// 移出租户，见 `AccountAdmin::remove_member_in_tenant`。
    pub async fn remove_member_in_tenant(&self, user: i64, tenant: &str) -> Result<(), AppErr> {
        let guard = self.member_guard(tenant)?;
        self.admin
            .remove_member_in_tenant(user, tenant, guard)
            .await
            .map_err(|e| self.failure(e))?;
        self.emit(AccountLifecycleEvent::MemberRemoved {
            user_id: user,
            tenant_id: tenant.to_owned(),
        })
        .await;
        self.record("member.remove", Some(user), Some(tenant), None);
        Ok(())
    }

    /// 单组织默认入口：查询用户在默认组织（`"default"`）中的角色。
    pub async fn find_role(&self, user: i64) -> Result<Option<String>, AppErr> {
        self.find_role_in_tenant(user, DEFAULT_TENANT).await
    }

    pub async fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AppErr> {
        let found = self.admin.find_role_in_tenant(user, tenant).await;
        found.map_err(|error| self.failure(error))
    }
}
