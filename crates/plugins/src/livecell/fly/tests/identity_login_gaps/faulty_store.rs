//! 注入身份存储查询故障的测试桩，用于验证存储故障不会误报为凭据错误或未登录。

use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, CredentialStatus, CredentialType, IdentityStatus, IdentityType,
    MembershipRecord, SessionKind, SessionWithUser, TenantInvitationRecord, TenantRecord, User,
    UserCredential, UserIdentity, UserMergeRecord, UserSession, UserStatus,
};
use crate::identity::store::{
    IdentityStore, MemoryIdentityStore, PageResult, TenancyStore, TenantSortBy, UserSortBy,
};
use kxed_core::auth::BoxFuture;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

type Bf<'a, T> = BoxFuture<'a, Result<T, IdentityError>>;

pub(super) struct FaultyFindStore {
    pub(super) inner: Arc<MemoryIdentityStore>,
    pub(super) fail: Arc<AtomicBool>,
}

impl FaultyFindStore {
    fn is_down(&self) -> bool {
        self.fail.load(Ordering::SeqCst)
    }
}

impl TenancyStore for FaultyFindStore {
    fn create_tenant<'a>(&'a self, t: TenantRecord) -> Bf<'a, bool> {
        self.inner.create_tenant(t)
    }
    fn find_tenant<'a>(&'a self, id: &'a str) -> Bf<'a, Option<TenantRecord>> {
        self.inner.find_tenant(id)
    }
    fn update_tenant<'a>(&'a self, t: TenantRecord) -> Bf<'a, TenantRecord> {
        self.inner.update_tenant(t)
    }
    fn list_tenants<'a>(
        &'a self,
        r: Option<&'a str>,
        s: TenantSortBy,
        o: u64,
        l: u64,
    ) -> Bf<'a, PageResult<TenantRecord>> {
        self.inner.list_tenants(r, s, o, l)
    }
    fn add_membership<'a>(&'a self, m: MembershipRecord) -> Bf<'a, bool> {
        self.inner.add_membership(m)
    }
    fn update_membership<'a>(&'a self, m: MembershipRecord) -> Bf<'a, MembershipRecord> {
        self.inner.update_membership(m)
    }
    fn find_active_membership<'a>(
        &'a self,
        t: &'a str,
        u: i64,
    ) -> Bf<'a, Option<MembershipRecord>> {
        self.inner.find_active_membership(t, u)
    }
    fn list_memberships_by_user(&self, u: i64) -> Bf<'_, Vec<MembershipRecord>> {
        self.inner.list_memberships_by_user(u)
    }
    fn list_memberships_by_tenant<'a>(
        &'a self,
        t: &'a str,
        o: u64,
        l: u64,
    ) -> Bf<'a, PageResult<MembershipRecord>> {
        self.inner.list_memberships_by_tenant(t, o, l)
    }
    fn count_active_members_with_roles<'a>(
        &'a self,
        t: &'a str,
        roles: &'a [String],
    ) -> Bf<'a, u64> {
        self.inner.count_active_members_with_roles(t, roles)
    }
    fn insert_tenant_invitation<'a>(
        &'a self,
        inv: TenantInvitationRecord,
    ) -> Bf<'a, TenantInvitationRecord> {
        self.inner.insert_tenant_invitation(inv)
    }
    fn find_tenant_invitation_by_hash<'a>(
        &'a self,
        h: &'a str,
    ) -> Bf<'a, Option<TenantInvitationRecord>> {
        self.inner.find_tenant_invitation_by_hash(h)
    }
    fn update_tenant_invitation<'a>(
        &'a self,
        inv: TenantInvitationRecord,
    ) -> Bf<'a, TenantInvitationRecord> {
        self.inner.update_tenant_invitation(inv)
    }
}

impl IdentityStore for FaultyFindStore {
    fn ping(&self) -> Bf<'_, ()> {
        self.inner.ping()
    }
    fn insert_user<'a>(&'a self, u: User) -> Bf<'a, User> {
        self.inner.insert_user(u)
    }
    fn find_user_by_id(&self, id: i64) -> Bf<'_, Option<User>> {
        if self.is_down() {
            return Box::pin(async { Err(IdentityError::unavailable("db down")) });
        }
        self.inner.find_user_by_id(id)
    }
    fn find_user_by_public_id<'a>(&'a self, r: &'a str, p: &'a str) -> Bf<'a, Option<User>> {
        self.inner.find_user_by_public_id(r, p)
    }
    fn update_user<'a>(&'a self, u: User) -> Bf<'a, User> {
        self.inner.update_user(u)
    }
    fn list_users<'a>(
        &'a self,
        r: Option<&'a str>,
        p: Option<&'a str>,
        s: UserSortBy,
        o: u64,
        l: u64,
    ) -> Bf<'a, PageResult<User>> {
        self.inner.list_users(r, p, s, o, l)
    }
    fn count_users_by_status<'a>(&'a self, r: &'a str, s: UserStatus) -> Bf<'a, u64> {
        self.inner.count_users_by_status(r, s)
    }
    fn revoke_realm_all_before<'a>(
        &'a self,
        r: &'a str,
        b: UtcTimestamp,
        reason: &'a str,
        a: &'a AuditActorStamp,
    ) -> Bf<'a, u64> {
        self.inner.revoke_realm_all_before(r, b, reason, a)
    }
    fn purge_expired_guests<'a>(&'a self, r: &'a str, b: UtcTimestamp, n: u64) -> Bf<'a, u64> {
        self.inner.purge_expired_guests(r, b, n)
    }
    fn insert_identity<'a>(&'a self, i: UserIdentity) -> Bf<'a, UserIdentity> {
        self.inner.insert_identity(i)
    }
    fn update_identity<'a>(&'a self, i: UserIdentity) -> Bf<'a, UserIdentity> {
        self.inner.update_identity(i)
    }
    fn find_identity_by_key<'a>(
        &'a self,
        s: &'a str,
        t: &'a IdentityType,
        k: &'a str,
    ) -> Bf<'a, Option<UserIdentity>> {
        if self.is_down() {
            return Box::pin(async { Err(IdentityError::unavailable("db down")) });
        }
        self.inner.find_identity_by_key(s, t, k)
    }
    fn find_identities_by_erased_hashes<'a>(
        &'a self,
        s: &'a str,
        t: &'a IdentityType,
        h: &'a [String],
    ) -> Bf<'a, Vec<UserIdentity>> {
        self.inner.find_identities_by_erased_hashes(s, t, h)
    }
    fn list_identities_by_user<'a>(
        &'a self,
        u: i64,
        st: Option<IdentityStatus>,
    ) -> Bf<'a, Vec<UserIdentity>> {
        self.inner.list_identities_by_user(u, st)
    }
    fn insert_credential<'a>(&'a self, c: UserCredential) -> Bf<'a, UserCredential> {
        self.inner.insert_credential(c)
    }
    fn update_credential<'a>(&'a self, c: UserCredential) -> Bf<'a, UserCredential> {
        self.inner.update_credential(c)
    }
    fn find_credential_by_id(&self, id: i64) -> Bf<'_, Option<UserCredential>> {
        self.inner.find_credential_by_id(id)
    }
    fn find_credential_by_lookup<'a>(
        &'a self,
        t: CredentialType,
        h: &'a str,
    ) -> Bf<'a, Option<UserCredential>> {
        self.inner.find_credential_by_lookup(t, h)
    }
    fn list_credentials_by_user<'a>(
        &'a self,
        u: i64,
        t: Option<CredentialType>,
        st: Option<CredentialStatus>,
    ) -> Bf<'a, Vec<UserCredential>> {
        self.inner.list_credentials_by_user(u, t, st)
    }
    fn force_rotate_passwords_in_realm<'a>(
        &'a self,
        r: &'a str,
        a: &'a AuditActorStamp,
    ) -> Bf<'a, u64> {
        self.inner.force_rotate_passwords_in_realm(r, a)
    }
    fn list_active_encrypted_credentials<'a>(
        &'a self,
        a: i64,
        l: u64,
    ) -> Bf<'a, Vec<UserCredential>> {
        self.inner.list_active_encrypted_credentials(a, l)
    }
    fn insert_session<'a>(&'a self, s: UserSession) -> Bf<'a, UserSession> {
        self.inner.insert_session(s)
    }
    fn find_session_with_user_by_token_hash<'a>(
        &'a self,
        h: &'a str,
    ) -> Bf<'a, Option<SessionWithUser>> {
        self.inner.find_session_with_user_by_token_hash(h)
    }
    fn find_session_by_id(&self, id: i64) -> Bf<'_, Option<UserSession>> {
        self.inner.find_session_by_id(id)
    }
    fn list_active_sessions_by_user(&self, u: i64, now: UtcTimestamp) -> Bf<'_, Vec<UserSession>> {
        self.inner.list_active_sessions_by_user(u, now)
    }
    fn touch_and_renew_session<'a>(
        &'a self,
        id: i64,
        exp: UtcTimestamp,
        seen: UtcTimestamp,
        ip: Option<&'a str>,
    ) -> Bf<'a, bool> {
        self.inner.touch_and_renew_session(id, exp, seen, ip)
    }
    fn revoke_session<'a>(&'a self, id: i64, r: &'a str, now: UtcTimestamp) -> Bf<'a, bool> {
        self.inner.revoke_session(id, r, now)
    }
    fn revoke_user_sessions<'a>(
        &'a self,
        u: i64,
        k: Option<SessionKind>,
        e: Option<i64>,
        r: &'a str,
        now: UtcTimestamp,
    ) -> Bf<'a, u64> {
        self.inner.revoke_user_sessions(u, k, e, r, now)
    }
    fn revoke_tenant_sessions<'a>(
        &'a self,
        t: &'a str,
        r: &'a str,
        now: UtcTimestamp,
    ) -> Bf<'a, u64> {
        self.inner.revoke_tenant_sessions(t, r, now)
    }
    fn switch_session_tenant<'a>(&'a self, id: i64, t: &'a str) -> Bf<'a, bool> {
        self.inner.switch_session_tenant(id, t)
    }
    fn purge_expired_sessions<'a>(
        &'a self,
        e: UtcTimestamp,
        r: UtcTimestamp,
        n: u64,
    ) -> Bf<'a, u64> {
        self.inner.purge_expired_sessions(e, r, n)
    }
    fn append_auth_event<'a>(&'a self, e: AuthEventRecord) -> Bf<'a, ()> {
        self.inner.append_auth_event(e)
    }
    fn list_auth_events_by_user(&self, u: i64, l: u64) -> Bf<'_, Vec<AuthEventRecord>> {
        self.inner.list_auth_events_by_user(u, l)
    }
    fn insert_user_merge<'a>(&'a self, m: UserMergeRecord) -> Bf<'a, UserMergeRecord> {
        self.inner.insert_user_merge(m)
    }
    fn find_merge_by_from_user(&self, u: i64) -> Bf<'_, Option<UserMergeRecord>> {
        self.inner.find_merge_by_from_user(u)
    }
}
