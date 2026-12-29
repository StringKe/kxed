//! 可注入存储故障（`auth_outage`）的测试存储包装器。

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

pub(super) struct FaultyStore {
    inner: MemoryIdentityStore,
    outage: Arc<AtomicBool>,
    revoke_before_key: AtomicBool,
}

impl FaultyStore {
    pub(super) fn new(outage: Arc<AtomicBool>) -> Self {
        Self {
            inner: MemoryIdentityStore::new(),
            outage,
            revoke_before_key: AtomicBool::new(false),
        }
    }

    /// 下一把 API key 落库之前先完成一次 `default` Realm 的紧急吊销。
    pub(super) fn revoking_realm_before_next_key(self) -> Self {
        self.revoke_before_key.store(true, Ordering::SeqCst);
        self
    }

    fn is_down(&self) -> bool {
        self.outage.load(Ordering::SeqCst)
    }
}

impl TenancyStore for FaultyStore {
    fn create_tenant<'a>(&'a self, t: TenantRecord) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.create_tenant(t)
    }
    fn find_tenant<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantRecord>, IdentityError>> {
        self.inner.find_tenant(id)
    }
    fn update_tenant<'a>(
        &'a self,
        t: TenantRecord,
    ) -> BoxFuture<'a, Result<TenantRecord, IdentityError>> {
        self.inner.update_tenant(t)
    }
    fn list_tenants<'a>(
        &'a self,
        r: Option<&'a str>,
        s: TenantSortBy,
        o: u64,
        l: u64,
    ) -> BoxFuture<'a, Result<PageResult<TenantRecord>, IdentityError>> {
        self.inner.list_tenants(r, s, o, l)
    }
    fn add_membership<'a>(
        &'a self,
        m: MembershipRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.add_membership(m)
    }
    fn update_membership<'a>(
        &'a self,
        m: MembershipRecord,
    ) -> BoxFuture<'a, Result<MembershipRecord, IdentityError>> {
        self.inner.update_membership(m)
    }
    fn find_active_membership<'a>(
        &'a self,
        t: &'a str,
        u: i64,
    ) -> BoxFuture<'a, Result<Option<MembershipRecord>, IdentityError>> {
        self.inner.find_active_membership(t, u)
    }
    fn list_memberships_by_user(
        &self,
        u: i64,
    ) -> BoxFuture<'_, Result<Vec<MembershipRecord>, IdentityError>> {
        self.inner.list_memberships_by_user(u)
    }
    fn list_memberships_by_tenant<'a>(
        &'a self,
        t: &'a str,
        o: u64,
        l: u64,
    ) -> BoxFuture<'a, Result<PageResult<MembershipRecord>, IdentityError>> {
        self.inner.list_memberships_by_tenant(t, o, l)
    }
    fn count_active_members_with_roles<'a>(
        &'a self,
        t: &'a str,
        roles: &'a [String],
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.count_active_members_with_roles(t, roles)
    }
    fn insert_tenant_invitation<'a>(
        &'a self,
        inv: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>> {
        self.inner.insert_tenant_invitation(inv)
    }
    fn find_tenant_invitation_by_hash<'a>(
        &'a self,
        h: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantInvitationRecord>, IdentityError>> {
        self.inner.find_tenant_invitation_by_hash(h)
    }
    fn update_tenant_invitation<'a>(
        &'a self,
        inv: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>> {
        self.inner.update_tenant_invitation(inv)
    }
}

impl IdentityStore for FaultyStore {
    fn ping(&self) -> BoxFuture<'_, Result<(), IdentityError>> {
        if self.is_down() {
            Box::pin(async { Err(IdentityError::unavailable("db down")) })
        } else {
            self.inner.ping()
        }
    }
    fn insert_user<'a>(&'a self, u: User) -> BoxFuture<'a, Result<User, IdentityError>> {
        self.inner.insert_user(u)
    }
    fn find_user_by_id(&self, id: i64) -> BoxFuture<'_, Result<Option<User>, IdentityError>> {
        self.inner.find_user_by_id(id)
    }
    fn find_user_by_public_id<'a>(
        &'a self,
        r: &'a str,
        p: &'a str,
    ) -> BoxFuture<'a, Result<Option<User>, IdentityError>> {
        self.inner.find_user_by_public_id(r, p)
    }
    fn update_user<'a>(&'a self, u: User) -> BoxFuture<'a, Result<User, IdentityError>> {
        self.inner.update_user(u)
    }
    fn list_users<'a>(
        &'a self,
        r: Option<&'a str>,
        p: Option<&'a str>,
        s: UserSortBy,
        o: u64,
        l: u64,
    ) -> BoxFuture<'a, Result<PageResult<User>, IdentityError>> {
        self.inner.list_users(r, p, s, o, l)
    }
    fn count_users_by_status<'a>(
        &'a self,
        r: &'a str,
        s: UserStatus,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.count_users_by_status(r, s)
    }
    fn revoke_realm_all_before<'a>(
        &'a self,
        r: &'a str,
        b: UtcTimestamp,
        reason: &'a str,
        a: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.revoke_realm_all_before(r, b, reason, a)
    }
    fn purge_expired_guests<'a>(
        &'a self,
        r: &'a str,
        b: UtcTimestamp,
        n: u64,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.purge_expired_guests(r, b, n)
    }
    fn insert_identity<'a>(
        &'a self,
        i: UserIdentity,
    ) -> BoxFuture<'a, Result<UserIdentity, IdentityError>> {
        self.inner.insert_identity(i)
    }
    fn update_identity<'a>(
        &'a self,
        i: UserIdentity,
    ) -> BoxFuture<'a, Result<UserIdentity, IdentityError>> {
        self.inner.update_identity(i)
    }
    fn find_identity_by_key<'a>(
        &'a self,
        s: &'a str,
        t: &'a IdentityType,
        k: &'a str,
    ) -> BoxFuture<'a, Result<Option<UserIdentity>, IdentityError>> {
        self.inner.find_identity_by_key(s, t, k)
    }
    fn find_identities_by_erased_hashes<'a>(
        &'a self,
        s: &'a str,
        t: &'a IdentityType,
        h: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<UserIdentity>, IdentityError>> {
        self.inner.find_identities_by_erased_hashes(s, t, h)
    }
    fn list_identities_by_user<'a>(
        &'a self,
        u: i64,
        st: Option<IdentityStatus>,
    ) -> BoxFuture<'a, Result<Vec<UserIdentity>, IdentityError>> {
        self.inner.list_identities_by_user(u, st)
    }
    fn insert_credential<'a>(
        &'a self,
        c: UserCredential,
    ) -> BoxFuture<'a, Result<UserCredential, IdentityError>> {
        Box::pin(async move {
            if c.credential_type == CredentialType::ApiKey
                && self.revoke_before_key.swap(false, Ordering::SeqCst)
            {
                let (now, actor) = (UtcTimestamp::now(), AuditActorStamp::system());
                self.inner
                    .revoke_realm_all_before("default", now, "race", &actor)
                    .await?;
            }
            self.inner.insert_credential(c).await
        })
    }
    fn update_credential<'a>(
        &'a self,
        c: UserCredential,
    ) -> BoxFuture<'a, Result<UserCredential, IdentityError>> {
        self.inner.update_credential(c)
    }
    fn find_credential_by_id(
        &self,
        id: i64,
    ) -> BoxFuture<'_, Result<Option<UserCredential>, IdentityError>> {
        self.inner.find_credential_by_id(id)
    }
    fn find_credential_by_lookup<'a>(
        &'a self,
        t: CredentialType,
        h: &'a str,
    ) -> BoxFuture<'a, Result<Option<UserCredential>, IdentityError>> {
        self.inner.find_credential_by_lookup(t, h)
    }
    fn list_credentials_by_user<'a>(
        &'a self,
        u: i64,
        t: Option<CredentialType>,
        st: Option<CredentialStatus>,
    ) -> BoxFuture<'a, Result<Vec<UserCredential>, IdentityError>> {
        // 让出一次执行权，像真实数据库那样让并发请求在这里交错。
        Box::pin(async move {
            tokio::task::yield_now().await;
            self.inner.list_credentials_by_user(u, t, st).await
        })
    }
    fn force_rotate_passwords_in_realm<'a>(
        &'a self,
        r: &'a str,
        a: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.force_rotate_passwords_in_realm(r, a)
    }
    fn list_active_encrypted_credentials<'a>(
        &'a self,
        a: i64,
        l: u64,
    ) -> BoxFuture<'a, Result<Vec<UserCredential>, IdentityError>> {
        self.inner.list_active_encrypted_credentials(a, l)
    }
    fn insert_session<'a>(
        &'a self,
        s: UserSession,
    ) -> BoxFuture<'a, Result<UserSession, IdentityError>> {
        self.inner.insert_session(s)
    }
    fn find_session_with_user_by_token_hash<'a>(
        &'a self,
        h: &'a str,
    ) -> BoxFuture<'a, Result<Option<SessionWithUser>, IdentityError>> {
        if self.is_down() {
            Box::pin(async { Err(IdentityError::unavailable("storage outage")) })
        } else {
            self.inner.find_session_with_user_by_token_hash(h)
        }
    }
    fn find_session_by_id(
        &self,
        id: i64,
    ) -> BoxFuture<'_, Result<Option<UserSession>, IdentityError>> {
        self.inner.find_session_by_id(id)
    }
    fn list_active_sessions_by_user(
        &self,
        u: i64,
        now: UtcTimestamp,
    ) -> BoxFuture<'_, Result<Vec<UserSession>, IdentityError>> {
        self.inner.list_active_sessions_by_user(u, now)
    }
    fn touch_and_renew_session<'a>(
        &'a self,
        id: i64,
        exp: UtcTimestamp,
        seen: UtcTimestamp,
        ip: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.touch_and_renew_session(id, exp, seen, ip)
    }
    fn revoke_session<'a>(
        &'a self,
        id: i64,
        r: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.revoke_session(id, r, now)
    }
    fn revoke_user_sessions<'a>(
        &'a self,
        u: i64,
        k: Option<SessionKind>,
        e: Option<i64>,
        r: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.revoke_user_sessions(u, k, e, r, now)
    }
    fn revoke_tenant_sessions<'a>(
        &'a self,
        t: &'a str,
        r: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.revoke_tenant_sessions(t, r, now)
    }
    fn switch_session_tenant<'a>(
        &'a self,
        id: i64,
        t: &'a str,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        self.inner.switch_session_tenant(id, t)
    }
    fn purge_expired_sessions<'a>(
        &'a self,
        e: UtcTimestamp,
        r: UtcTimestamp,
        n: u64,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        self.inner.purge_expired_sessions(e, r, n)
    }
    fn append_auth_event<'a>(
        &'a self,
        e: AuthEventRecord,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        self.inner.append_auth_event(e)
    }
    fn list_auth_events_by_user(
        &self,
        u: i64,
        l: u64,
    ) -> BoxFuture<'_, Result<Vec<AuthEventRecord>, IdentityError>> {
        self.inner.list_auth_events_by_user(u, l)
    }
    fn insert_user_merge<'a>(
        &'a self,
        m: UserMergeRecord,
    ) -> BoxFuture<'a, Result<UserMergeRecord, IdentityError>> {
        self.inner.insert_user_merge(m)
    }
    fn find_merge_by_from_user(
        &self,
        u: i64,
    ) -> BoxFuture<'_, Result<Option<UserMergeRecord>, IdentityError>> {
        self.inner.find_merge_by_from_user(u)
    }
}
