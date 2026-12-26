use super::*;

impl TenancyStore for CountingIdentityStore {
    fn create_tenant<'a>(
        &'a self,
        tenant: TenantRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.create_tenant(tenant)
    }

    fn find_tenant<'a>(
        &'a self,
        tenant_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantRecord>, IdentityError>> {
        self.counts.find_tenant.fetch_add(1, Ordering::SeqCst);
        self.inner.find_tenant(tenant_id)
    }

    fn update_tenant<'a>(
        &'a self,
        tenant: TenantRecord,
    ) -> BoxFuture<'a, Result<TenantRecord, IdentityError>> {
        self.inner.update_tenant(tenant)
    }

    fn list_tenants<'a>(
        &'a self,
        realm_id: Option<&'a str>,
        sort: TenantSortBy,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<TenantRecord>, IdentityError>> {
        self.inner.list_tenants(realm_id, sort, offset, limit)
    }

    fn add_membership<'a>(
        &'a self,
        membership: MembershipRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.add_membership(membership)
    }

    fn update_membership<'a>(
        &'a self,
        membership: MembershipRecord,
    ) -> BoxFuture<'a, Result<MembershipRecord, IdentityError>> {
        self.inner.update_membership(membership)
    }

    fn find_active_membership<'a>(
        &'a self,
        tenant_id: &'a str,
        user_id: i64,
    ) -> BoxFuture<'a, Result<Option<MembershipRecord>, IdentityError>> {
        self.counts
            .find_active_membership
            .fetch_add(1, Ordering::SeqCst);
        self.inner.find_active_membership(tenant_id, user_id)
    }

    fn list_memberships_by_user(
        &self,
        user_id: i64,
    ) -> BoxFuture<'_, Result<Vec<MembershipRecord>, IdentityError>> {
        self.inner.list_memberships_by_user(user_id)
    }

    fn list_memberships_by_tenant<'a>(
        &'a self,
        tenant_id: &'a str,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<MembershipRecord>, IdentityError>> {
        self.inner
            .list_memberships_by_tenant(tenant_id, offset, limit)
    }

    fn count_active_members_with_roles<'a>(
        &'a self,
        tenant_id: &'a str,
        roles: &'a [String],
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.count_active_members_with_roles(tenant_id, roles)
    }

    fn insert_tenant_invitation<'a>(
        &'a self,
        invitation: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>> {
        self.inner.insert_tenant_invitation(invitation)
    }

    fn find_tenant_invitation_by_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantInvitationRecord>, IdentityError>> {
        self.inner.find_tenant_invitation_by_hash(token_hash)
    }

    fn update_tenant_invitation<'a>(
        &'a self,
        invitation: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>> {
        self.inner.update_tenant_invitation(invitation)
    }
}
