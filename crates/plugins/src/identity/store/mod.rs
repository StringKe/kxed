//! 统一身份存储层契约：支持 `MemoryIdentityStore` 与 `SqlIdentityStore`（TiDB / MySQL 8 / PostgreSQL / SQLite）。

mod memory;
#[cfg(feature = "seaorm")]
pub mod sql;
mod tables;
mod tenancy;

pub use memory::MemoryIdentityStore;
#[cfg(feature = "seaorm")]
pub use sql::SqlIdentityStore;
pub use tables::IdentityTables;
pub use tenancy::{TenancyStore, is_tenant_active};

use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, CredentialStatus, CredentialType, IdentityStatus, IdentityType, SessionKind,
    SessionWithUser, User, UserCredential, UserIdentity, UserMergeRecord, UserSession, UserStatus,
};
use kxed_core::auth::BoxFuture;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UserSortBy {
    #[default]
    IdAsc,
    IdDesc,
    CreatedAtDesc,
    IdentifierAsc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TenantSortBy {
    #[default]
    IdAsc,
    IdDesc,
    NameAsc,
    NameDesc,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageResult<T> {
    pub items: Vec<T>,
    pub total: u64,
}

/// 身份存储后端核心异步契约（继承 [`TenancyStore`]）：显式列投影零 `SELECT *`，所有写操作均携带审计操作人戳。
pub trait IdentityStore: TenancyStore + Send + Sync + 'static {
    /// 是否为进程内存储（例如 [`MemoryIdentityStore`]）；多进程拓扑下由 `identity` 本地数据面守卫拦截。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 进程内存储判定：`Ok(true)` 确定进程内，`Ok(false)` 确定共享，`Err(reason)` 无法确认。
    fn check_process_local(&self) -> Result<bool, String> {
        Ok(self.is_process_local())
    }

    /// 健康探测（供 `auth_outage` readiness 探测使用）。
    fn ping(&self) -> BoxFuture<'_, Result<(), IdentityError>>;

    /// 插入新主体（校验 `uk_users_realm_public_id` 唯一）。
    fn insert_user<'a>(&'a self, user: User) -> BoxFuture<'a, Result<User, IdentityError>>;

    /// 单事务原子写入主体、初始身份与可选初始凭据，任意唯一冲突整体回滚零孤儿行。
    fn register_account_atomic<'a>(
        &'a self,
        user: User,
        identity: UserIdentity,
        credential: Option<UserCredential>,
    ) -> BoxFuture<'a, Result<(User, UserIdentity), IdentityError>> {
        Box::pin(async move {
            let saved_user = self.insert_user(user).await?;
            let saved_id = self.insert_identity(identity).await?;
            if let Some(cred) = credential {
                self.insert_credential(cred).await?;
            }
            Ok((saved_user, saved_id))
        })
    }

    /// 按主键查询主体（含软删，由调用方决定是否过滤 `deleted_at`）。
    fn find_user_by_id(&self, user_id: i64) -> BoxFuture<'_, Result<Option<User>, IdentityError>>;

    /// 按 `(realm_id, public_id)` 查询主体。
    fn find_user_by_public_id<'a>(
        &'a self,
        realm_id: &'a str,
        public_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<User>, IdentityError>>;

    /// 更新主体状态、安全戳、撤销水位、语言/时区偏好或软删字段（校验 `lock_version`）。
    fn update_user<'a>(&'a self, user: User) -> BoxFuture<'a, Result<User, IdentityError>>;

    /// 列出指定 Realm 下的主体（支持标识前缀过滤、排序、偏移与总数）。
    fn list_users<'a>(
        &'a self,
        realm_id: Option<&'a str>,
        identifier_prefix: Option<&'a str>,
        sort: UserSortBy,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<User>, IdentityError>>;

    /// 统计指定 Realm 下某状态的未软删主体数。
    fn count_users_by_status<'a>(
        &'a self,
        realm_id: &'a str,
        status: UserStatus,
    ) -> BoxFuture<'a, Result<u64, IdentityError>>;

    /// 一键全 Realm 应急撤权：推进该 Realm 所有未软删主体的 `revoked_before_at` 与 `security_stamp`，并原子吊销其全部活跃会话与有效 API key（清空 `lookup_hash`）；返回受影响主体数。
    fn revoke_realm_all_before<'a>(
        &'a self,
        realm_id: &'a str,
        before: UtcTimestamp,
        reason: &'a str,
        actor: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>>;

    /// 分批清理指定 Realm 下早于 `created_before` 建号、未转正且无活跃会话的 `guest` 主体及其会话、标识与凭据；不得触及其他 Realm。
    fn purge_expired_guests<'a>(
        &'a self,
        realm_id: &'a str,
        created_before: UtcTimestamp,
        batch_size: u64,
    ) -> BoxFuture<'a, Result<u64, IdentityError>>;

    /// 插入识别标识（强制执行三把唯一锁：`uk_uid_scope_type_key`、`uk_uid_scope_type_erased_lock`、`uk_uid_active_slot`）。
    fn insert_identity<'a>(
        &'a self,
        identity: UserIdentity,
    ) -> BoxFuture<'a, Result<UserIdentity, IdentityError>>;

    /// 更新识别标识（解绑、换绑、匿名化、释放冷静期锁或恢复原行）。
    fn update_identity<'a>(
        &'a self,
        identity: UserIdentity,
    ) -> BoxFuture<'a, Result<UserIdentity, IdentityError>>;

    /// 按 `(scope_key, identity_type, identifier_key)` 精确查标识（含 `unbound` 与软删历史行）。
    fn find_identity_by_key<'a>(
        &'a self,
        scope_key: &'a str,
        identity_type: &'a IdentityType,
        identifier_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<UserIdentity>, IdentityError>>;

    /// 按盲索引候选集查询已注销/已删除标识行（支持密钥轮换 `IN (...)` 查询）。
    fn find_identities_by_erased_hashes<'a>(
        &'a self,
        scope_key: &'a str,
        identity_type: &'a IdentityType,
        candidate_hashes: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<UserIdentity>, IdentityError>>;

    /// 列出主体的全部识别标识（可选过滤状态）。
    fn list_identities_by_user<'a>(
        &'a self,
        user_id: i64,
        status: Option<IdentityStatus>,
    ) -> BoxFuture<'a, Result<Vec<UserIdentity>, IdentityError>>;

    /// 插入认证凭据（强制 `password`/`totp`/`withdrawal_pin`/`recovery_code` 的 `lookup_hash IS NULL`）。
    fn insert_credential<'a>(
        &'a self,
        credential: UserCredential,
    ) -> BoxFuture<'a, Result<UserCredential, IdentityError>>;

    /// 更新认证凭据（轮换、吊销、消费恢复码、更新 `last_used_at` / `sign_count` / `last_step`）。
    fn update_credential<'a>(
        &'a self,
        credential: UserCredential,
    ) -> BoxFuture<'a, Result<UserCredential, IdentityError>>;

    fn find_credential_by_id(
        &self,
        credential_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserCredential>, IdentityError>>;

    /// 按 `(credential_type, lookup_hash)` O(1) 反查 `api_key` 或 `passkey`。
    fn find_credential_by_lookup<'a>(
        &'a self,
        credential_type: CredentialType,
        lookup_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<UserCredential>, IdentityError>>;

    /// 列出主体指定类型的凭据（可选过滤状态）。
    fn list_credentials_by_user<'a>(
        &'a self,
        user_id: i64,
        credential_type: Option<CredentialType>,
        status: Option<CredentialStatus>,
    ) -> BoxFuture<'a, Result<Vec<UserCredential>, IdentityError>>;

    /// 批量标记某 Realm 下所有活跃密码凭据 `is_must_rotate = true`。
    fn force_rotate_passwords_in_realm<'a>(
        &'a self,
        realm_id: &'a str,
        actor: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>>;

    /// 列出全部活跃加密凭据（供 `rekey-secrets` 密钥轮换分批重加密使用）。
    fn list_active_encrypted_credentials<'a>(
        &'a self,
        after_id: i64,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<UserCredential>, IdentityError>>;

    /// 签发并落库在线会话（强制 `uk_usess_token_hash` 与 `uk_usess_single_device` 唯一锁）。
    fn insert_session<'a>(
        &'a self,
        session: UserSession,
    ) -> BoxFuture<'a, Result<UserSession, IdentityError>>;

    /// 单次 `JOIN` 鉴权热路径：按 `token_hash` 同时读取会话、主体与可选模拟操作人。
    fn find_session_with_user_by_token_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<SessionWithUser>, IdentityError>>;

    fn find_session_by_id(
        &self,
        session_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserSession>, IdentityError>>;

    /// 列出主体当前活跃会话（按 `created_at ASC` 排序）。
    fn list_active_sessions_by_user(
        &self,
        user_id: i64,
        now: UtcTimestamp,
    ) -> BoxFuture<'_, Result<Vec<UserSession>, IdentityError>>;

    /// 原子条件续期与活跃时间更新（仅在 `revoked_at IS NULL` 时生效且不超过 `absolute_expires_at`）。
    fn touch_and_renew_session<'a>(
        &'a self,
        session_id: i64,
        new_expires_at: UtcTimestamp,
        last_seen_at: UtcTimestamp,
        last_seen_ip: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, IdentityError>>;

    /// 吊销单条会话（清空 `active_single_device_key`）。
    fn revoke_session<'a>(
        &'a self,
        session_id: i64,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<bool, IdentityError>>;

    /// 吊销主体全部（或按类型/排除当前会话）活跃会话。
    fn revoke_user_sessions<'a>(
        &'a self,
        user_id: i64,
        session_kind: Option<SessionKind>,
        except_session_id: Option<i64>,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>>;

    /// 吊销某租户下的全部活跃会话。
    fn revoke_tenant_sessions<'a>(
        &'a self,
        tenant_id: &'a str,
        reason: &'a str,
        now: UtcTimestamp,
    ) -> BoxFuture<'a, Result<u64, IdentityError>>;

    /// 原子切换会话所属租户（保留原 `absolute_expires_at` 硬上限）。
    fn switch_session_tenant<'a>(
        &'a self,
        session_id: i64,
        new_tenant_id: &'a str,
    ) -> BoxFuture<'a, Result<bool, IdentityError>>;

    /// 分批清理已过期或超过保留期的已吊销会话。
    fn purge_expired_sessions<'a>(
        &'a self,
        expired_before: UtcTimestamp,
        revoked_before: UtcTimestamp,
        batch_size: u64,
    ) -> BoxFuture<'a, Result<u64, IdentityError>>;

    /// 写入不可变认证安全流水。
    fn append_auth_event<'a>(
        &'a self,
        event: AuthEventRecord,
    ) -> BoxFuture<'a, Result<(), IdentityError>>;

    /// 查询主体最近认证安全流水。
    fn list_auth_events_by_user(
        &self,
        user_id: i64,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<AuthEventRecord>, IdentityError>>;

    /// 记录受控账号合并裁决（强约束 `from_user_id` 唯一）。
    fn insert_user_merge<'a>(
        &'a self,
        merge: UserMergeRecord,
    ) -> BoxFuture<'a, Result<UserMergeRecord, IdentityError>>;

    fn find_merge_by_from_user(
        &self,
        from_user_id: i64,
    ) -> BoxFuture<'_, Result<Option<UserMergeRecord>, IdentityError>>;
}

pub type SharedIdentityStore = Arc<dyn IdentityStore>;
