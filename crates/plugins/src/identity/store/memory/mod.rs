//! `MemoryIdentityStore`：完整模拟四表唯一锁、三把身份锁、单机互斥与乐观锁的内存实现。

mod credentials;
mod sessions;
mod state;
mod tenancy;
mod users;
mod users_batch;

pub use state::MemoryIdentityStore;
use state::MemoryState;

use super::{IdentityStore, PageResult, UserSortBy};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, CredentialStatus, CredentialType, IdentityStatus, IdentityType, SessionKind,
    SessionWithUser, User, UserCredential, UserIdentity, UserMergeRecord, UserSession, UserStatus,
};
use kxed_core::auth::BoxFuture;

impl IdentityStore for MemoryIdentityStore {
    fn is_process_local(&self) -> bool {
        true
    }

    fn ping(&self) -> BoxFuture<'_, Result<(), IdentityError>> {
        Box::pin(async move { self.check_available() })
    }

    fn insert_user<'a>(&'a self, user: User) -> BoxFuture<'a, Result<User, IdentityError>> {
        Box::pin(async move { self.op_insert_user(user) })
    }

    fn register_account_atomic<'a>(
        &'a self,
        user: User,
        identity: UserIdentity,
        credential: Option<UserCredential>,
    ) -> BoxFuture<'a, Result<(User, UserIdentity), IdentityError>> {
        Box::pin(async move { self.op_register_account_atomic(user, identity, credential) })
    }

    fn find_user_by_id(&self, user_id: i64) -> BoxFuture<'_, Result<Option<User>, IdentityError>> {
        Box::pin(async move { Ok(self.read_state()?.users.get(&user_id).cloned()) })
    }

    fn find_user_by_public_id<'a>(
        &'a self,
        realm_id: &'a str,
        public_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<User>, IdentityError>> {
        Box::pin(async move { self.op_find_user_by_public_id(realm_id, public_id) })
    }

    fn update_user<'a>(&'a self, user: User) -> BoxFuture<'a, Result<User, IdentityError>> {
        Box::pin(async move { self.op_update_user(user) })
    }

    fn list_users<'a>(
        &'a self,
        realm_id: Option<&'a str>,
        identifier_prefix: Option<&'a str>,
        sort: UserSortBy,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<User>, IdentityError>> {
        Box::pin(
            async move { self.op_list_users(realm_id, identifier_prefix, sort, offset, limit) },
        )
    }

    fn count_users_by_status<'a>(
        &'a self,
        realm_id: &'a str,
        status: UserStatus,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move { self.op_count_users_by_status(realm_id, status) })
    }

    fn revoke_realm_all_before<'a>(
        &'a self,
        realm_id: &'a str,
        before: UtcTimestamp,
        reason: &'a str,
        actor: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move { self.op_revoke_realm_all_before(realm_id, before, reason, actor) })
    }

    fn purge_expired_guests<'a>(
        &'a self,
        realm_id: &'a str,
        created_before: UtcTimestamp,
        batch_size: u64,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move { self.op_purge_expired_guests(realm_id, created_before, batch_size) })
    }

    fn insert_identity<'a>(
        &'a self,
        identity: UserIdentity,
    ) -> BoxFuture<'a, Result<UserIdentity, IdentityError>> {
        Box::pin(async move { self.op_insert_identity(identity) })
    }

    fn update_identity<'a>(
        &'a self,
        identity: UserIdentity,
    ) -> BoxFuture<'a, Result<UserIdentity, IdentityError>> {
        Box::pin(async move { self.op_update_identity(identity) })
    }

    fn find_identity_by_key<'a>(
        &'a self,
        scope_key: &'a str,
        identity_type: &'a IdentityType,
        identifier_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<UserIdentity>, IdentityError>> {
        Box::pin(
            async move { self.op_find_identity_by_key(scope_key, identity_type, identifier_key) },
        )
    }

    fn find_identities_by_erased_hashes<'a>(
        &'a self,
        scope_key: &'a str,
        identity_type: &'a IdentityType,
        candidate_hashes: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<UserIdentity>, IdentityError>> {
        Box::pin(async move {
            self.op_find_identities_by_erased_hashes(scope_key, identity_type, candidate_hashes)
        })
    }

    fn list_identities_by_user<'a>(
        &'a self,
        user_id: i64,
        status: Option<IdentityStatus>,
    ) -> BoxFuture<'a, Result<Vec<UserIdentity>, IdentityError>> {
        Box::pin(async move { self.op_list_identities_by_user(user_id, status) })
    }

    fn insert_credential<'a>(
        &'a self,
        credential: UserCredential,
    ) -> BoxFuture<'a, Result<UserCredential, IdentityError>> {
        Box::pin(async move { self.op_insert_credential(credential) })
    }

    fn update_credential<'a>(
        &'a self,
        credential: UserCredential,
    ) -> BoxFuture<'a, Result<UserCredential, IdentityError>> {
        Box::pin(async move { self.op_update_credential(credential) })
    }

    fn find_credential_by_id(
        &self,
        credential_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserCredential>, IdentityError>> {
        Box::pin(async move { Ok(self.read_state()?.credentials.get(&credential_id).cloned()) })
    }

    fn find_credential_by_lookup<'a>(
        &'a self,
        credential_type: CredentialType,
        lookup_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<UserCredential>, IdentityError>> {
        Box::pin(async move { self.op_find_credential_by_lookup(credential_type, lookup_hash) })
    }

    fn list_credentials_by_user<'a>(
        &'a self,
        user_id: i64,
        credential_type: Option<CredentialType>,
        status: Option<CredentialStatus>,
    ) -> BoxFuture<'a, Result<Vec<UserCredential>, IdentityError>> {
        Box::pin(async move { self.op_list_credentials_by_user(user_id, credential_type, status) })
    }

    fn force_rotate_passwords_in_realm<'a>(
        &'a self,
        realm_id: &'a str,
        actor: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move { self.op_force_rotate_passwords_in_realm(realm_id, actor) })
    }

    fn list_active_encrypted_credentials<'a>(
        &'a self,
        after_id: i64,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<UserCredential>, IdentityError>> {
        Box::pin(async move { self.op_list_active_encrypted_credentials(after_id, limit) })
    }

    fn insert_session<'a>(
        &'a self,
        session: UserSession,
    ) -> BoxFuture<'a, Result<UserSession, IdentityError>> {
        Box::pin(async move { self.op_insert_session(session) })
    }

    fn find_session_with_user_by_token_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<SessionWithUser>, IdentityError>> {
        Box::pin(async move { self.op_find_session_with_user(token_hash) })
    }

    fn find_session_by_id(
        &self,
        session_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserSession>, IdentityError>> {
        Box::pin(async move { Ok(self.read_state()?.sessions.get(&session_id).cloned()) })
    }

    fn list_active_sessions_by_user(
        &self,
        user_id: i64,
        now: UtcTimestamp,
    ) -> BoxFuture<'_, Result<Vec<UserSession>, IdentityError>> {
        Box::pin(async move { self.op_list_active_sessions_by_user(user_id, now) })
    }

    fn touch_and_renew_session<'a>(
        &'a self,
        session_id: i64,
        new_expires_at: UtcTimestamp,
        last_seen_at: UtcTimestamp,
        last_seen_ip: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        Box::pin(async move {
            self.op_touch_and_renew_session(session_id, new_expires_at, last_seen_at, last_seen_ip)
        })
    }

    fn revoke_session<'a>(
        &'a self,
        session_id: i64,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        Box::pin(async move { self.op_revoke_session(session_id, reason, now) })
    }

    fn revoke_user_sessions<'a>(
        &'a self,
        user_id: i64,
        session_kind: Option<SessionKind>,
        except_session_id: Option<i64>,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move {
            self.op_revoke_user_sessions(user_id, session_kind, except_session_id, reason, now)
        })
    }

    fn revoke_tenant_sessions<'a>(
        &'a self,
        tenant_id: &'a str,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move { self.op_revoke_tenant_sessions(tenant_id, reason, now) })
    }

    fn switch_session_tenant<'a>(
        &'a self,
        session_id: i64,
        new_tenant_id: &'a str,
    ) -> BoxFuture<'a, Result<bool, IdentityError>> {
        Box::pin(async move { self.op_switch_session_tenant(session_id, new_tenant_id) })
    }

    fn purge_expired_sessions<'a>(
        &'a self,
        expired_before: UtcTimestamp,
        revoked_before: UtcTimestamp,
        batch_size: u64,
    ) -> BoxFuture<'a, Result<u64, IdentityError>> {
        Box::pin(async move {
            self.op_purge_expired_sessions(expired_before, revoked_before, batch_size)
        })
    }

    fn append_auth_event<'a>(
        &'a self,
        event: AuthEventRecord,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async move {
            self.write_state()?.auth_events.push(event);
            Ok(())
        })
    }

    fn list_auth_events_by_user(
        &self,
        user_id: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<AuthEventRecord>, IdentityError>> {
        Box::pin(async move { self.op_list_auth_events_by_user(user_id, limit) })
    }

    fn insert_user_merge<'a>(
        &'a self,
        merge: UserMergeRecord,
    ) -> BoxFuture<'a, Result<UserMergeRecord, IdentityError>> {
        Box::pin(async move { self.op_insert_merge(merge) })
    }

    fn find_merge_by_from_user(
        &self,
        from_user_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserMergeRecord>, IdentityError>> {
        Box::pin(async move { Ok(self.read_state()?.merges.get(&from_user_id).cloned()) })
    }
}
