mod memory;
#[cfg(any(
    feature = "auth-redis",
    all(feature = "auth-oauth-provider", feature = "redis")
))]
mod redis;
mod results;
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth-oauth-provider", feature = "seaorm")
))]
mod sql;
mod tables;

pub use memory::MemoryOAuthProviderStore;

/// 已投递或已放弃的登出投递留 7 天供排查，之后随过期记录一起清理。
pub(super) const FINISHED_LOGOUT_RETENTION_SECS: i64 = 7 * 24 * 60 * 60;
#[cfg(any(
    feature = "auth-redis",
    all(feature = "auth-oauth-provider", feature = "redis")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "auth-redis",
        all(feature = "auth-oauth-provider", feature = "redis")
    )))
)]
pub use redis::RedisOAuthProviderStore;
pub use results::{AuthCodeConsumeResult, DevicePollResult, RefreshConsumeResult};
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth-oauth-provider", feature = "seaorm")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "auth-sql",
        all(feature = "auth-oauth-provider", feature = "seaorm")
    )))
)]
pub use sql::SqlOAuthProviderStore;
#[cfg(all(
    any(
        feature = "auth-sql",
        all(feature = "auth-oauth-provider", feature = "seaorm")
    ),
    feature = "seaorm-migration"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        any(
            feature = "auth-sql",
            all(feature = "auth-oauth-provider", feature = "seaorm")
        ),
        feature = "seaorm-migration"
    )))
)]
pub use sql::{oauth_provider_migrations, oauth_provider_migrations_with_tables};
pub use tables::{
    DEFAULT_OAUTH_AUTH_CODES_TABLE, DEFAULT_OAUTH_CLIENTS_TABLE, DEFAULT_OAUTH_CONSENTS_TABLE,
    DEFAULT_OAUTH_DEVICE_CODES_TABLE, DEFAULT_OAUTH_LOGOUT_DELIVERIES_TABLE,
    DEFAULT_OAUTH_TOKENS_TABLE, OAuthProviderTables,
};

#[cfg(all(test, feature = "seaorm-sqlite"))]
pub(crate) fn sql_ddl_for_test(
    dialect: crate::seaorm::SqlDialect,
    tables: &OAuthProviderTables,
    actor_id: kxed_core::audit::ActorIdKind,
) -> Vec<String> {
    sql::create_statements_for_test(dialect, tables, actor_id)
}

use super::{
    LogoutDeliveryJob, LogoutDeliveryStatus, OAuthProviderError, StoredAuthCode, StoredClient,
    StoredConsent, StoredDeviceCode, StoredToken,
};
use std::future::Future;
use std::pin::Pin;

pub type ProviderStoreFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, OAuthProviderError>> + Send + 'a>>;

/// OAuth 2.1 / OIDC / Device Code 服务端持久化抽象 trait。
pub trait OAuthProviderStore: Send + Sync + 'static {
    /// 判断本实现是否仅限单进程内存（用于集群拓扑预检）。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 进程内存储判定：`Ok(true)` 确定进程内，`Ok(false)` 确定共享，`Err(reason)` 无法确认。
    fn check_process_local(&self) -> Result<bool, String> {
        Ok(self.is_process_local())
    }

    /// 写入或更新客户端记录（静态配置同步、控制台管理或 RFC 7591 动态注册）。
    fn upsert_client<'a>(&'a self, client: StoredClient) -> ProviderStoreFuture<'a, ()>;

    /// 按 `client_id` 查找客户端。
    fn find_client<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredClient>>;

    /// 列出全部未删除的客户端（按创建时间倒序）。
    fn list_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 删除指定客户端记录（存在返回 `true`）。
    fn delete_client<'a>(&'a self, client_id: &'a str) -> ProviderStoreFuture<'a, bool> {
        let _ = client_id;
        Box::pin(async { Ok(false) })
    }

    /// 记录客户端与匹配密钥的最近使用时间。
    fn touch_client_used<'a>(
        &'a self,
        client_id: &'a str,
        secret_id: Option<&'a str>,
        now: i64,
    ) -> ProviderStoreFuture<'a, ()> {
        let _ = (client_id, secret_id, now);
        Box::pin(async { Ok(()) })
    }

    /// 列出全部处于活跃状态且配置了 `backchannel_logout_uri` 的客户端（供离职/锁定与单点登出全量广播）。
    fn list_backchannel_logout_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 写入一次性授权码（仅存哈希）。
    fn save_auth_code<'a>(&'a self, code: StoredAuthCode) -> ProviderStoreFuture<'a, ()>;

    /// 原子单次消费授权码；二次消费返回 `Replayed` 并立即吊销同 `grant_id` 令牌。
    fn consume_auth_code<'a>(
        &'a self,
        code_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, AuthCodeConsumeResult>;

    /// 持久化一条 Access（JWT `jti` / Opaque）或 Refresh 令牌记录。
    fn save_token<'a>(&'a self, token: StoredToken) -> ProviderStoreFuture<'a, ()>;

    /// 按 `token_hash` 查找令牌（用于 Opaque 验证、JWT 撤销核查、RFC 7662 内省与 RFC 7009 撤销）。
    fn find_token<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredToken>>;

    /// 原子消费并轮换 Refresh Token；若已被消费则返回 `Replayed` 并吊销整条 `family_id` 链。
    fn consume_refresh_token<'a>(
        &'a self,
        token_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, RefreshConsumeResult>;

    /// 吊销单条令牌。
    fn revoke_token<'a>(&'a self, token_hash: &'a str, now: i64) -> ProviderStoreFuture<'a, bool>;

    /// 按 `grant_id` 吊销该次授权产生的全部令牌（授权码重放时触发）。
    fn revoke_grant<'a>(&'a self, grant_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64>;

    /// 按 `family_id` 吊销整条刷新链及关联访问令牌（Refresh 重放时触发）。
    fn revoke_family<'a>(&'a self, family_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64>;

    /// 按 `client_id` 立即吊销该客户端签发的全部未撤销令牌。
    fn revoke_client_tokens<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        let _ = (client_id, now);
        Box::pin(async { Ok(0) })
    }

    /// 按 `client_id` 与 `subject` 立即吊销该员工在此客户端的全部未撤销令牌。
    fn revoke_client_subject_tokens<'a>(
        &'a self,
        client_id: &'a str,
        subject: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        let _ = (client_id, subject, now);
        Box::pin(async { Ok(0) })
    }

    /// 列出指定客户端当前未过期且未吊销的令牌（供控制台授权与令牌管理）。
    fn list_client_tokens<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, Vec<StoredToken>> {
        let _ = (client_id, now);
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 查询指定客户端下当前拥有活跃令牌或有效同意记录的全部主体集合。
    fn list_client_active_subjects<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        let _ = (client_id, now);
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 查询主体在某会话或全局下仍活跃（或曾经授权过）的客户端 ID 集合。
    fn active_clients_for_subject<'a>(
        &'a self,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, Vec<String>>;

    /// 保存或更新用户对客户端的授权同意记录。
    fn save_consent<'a>(&'a self, consent: StoredConsent) -> ProviderStoreFuture<'a, ()>;

    /// 查找用户对客户端的有效同意记录。
    fn find_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredConsent>>;

    /// 列出指定客户端全部有效的用户同意记录。
    fn list_client_consents<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Vec<StoredConsent>> {
        let _ = client_id;
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 撤销单个用户对指定客户端的授权同意记录。
    fn revoke_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        let _ = (subject, client_id, now);
        Box::pin(async { Ok(false) })
    }

    /// 撤销指定客户端的全部有效用户同意记录。
    fn revoke_client_consents<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        let _ = (client_id, now);
        Box::pin(async { Ok(0) })
    }

    /// 写入 RFC 8628 设备授权记录。
    fn save_device_code<'a>(&'a self, device: StoredDeviceCode) -> ProviderStoreFuture<'a, ()>;

    /// 按 `user_code_hash` 查找待确认的设备记录（供用户确认页展示）。
    fn find_device_by_user_code<'a>(
        &'a self,
        user_code_hash: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredDeviceCode>>;

    /// 原子批准设备授权请求（仅 `pending` 且未过期可转入 `approved`）。
    #[allow(clippy::too_many_arguments)]
    fn approve_device_code<'a>(
        &'a self,
        user_code_hash: &'a str,
        subject: &'a str,
        sid: Option<&'a str>,
        auth_time: i64,
        acr: Option<&'a str>,
        amr: Vec<String>,
        tenant: Option<&'a str>,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool>;

    /// 原子拒绝设备授权请求（仅 `pending` 可转入 `denied`）。
    fn deny_device_code<'a>(
        &'a self,
        user_code_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool>;

    /// 客户端轮询设备码：处理 `slow_down` 节流、待定、拒绝、过期，并在 `approved` 时原子消费为 `consumed`。
    fn poll_device_code<'a>(
        &'a self,
        device_code_hash: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, DevicePollResult>;

    /// 写入待派发的 Back-Channel Logout 任务。
    fn enqueue_logout_delivery<'a>(&'a self, job: LogoutDeliveryJob)
    -> ProviderStoreFuture<'a, ()>;

    /// 拉取到期需要派发的 Back-Channel Logout 任务批次。
    fn due_logout_deliveries<'a>(
        &'a self,
        now: i64,
        limit: usize,
    ) -> ProviderStoreFuture<'a, Vec<LogoutDeliveryJob>>;

    /// 原子认领一批到期且无有效租约的 Back-Channel Logout 任务，写入 `lease_owner` 与 `lease_until` 防止多实例重复投递。
    fn claim_due_logout_deliveries<'a>(
        &'a self,
        lease_owner: &'a str,
        now: i64,
        lease_until: i64,
        limit: usize,
    ) -> ProviderStoreFuture<'a, Vec<LogoutDeliveryJob>> {
        let _ = (lease_owner, lease_until);
        self.due_logout_deliveries(now, limit)
    }

    /// 在核对当前租约仍归属 `lease_owner` 的前提下更新 Back-Channel Logout 任务状态与下次重试时间，并释放当前租约。
    /// 若租约已过期并被其他实例接管或已完结，则放弃回写并返回 `Ok(false)`，防止旧 worker 将已投递任务改回待投递。
    fn update_logout_delivery<'a>(
        &'a self,
        jti: &'a str,
        lease_owner: &'a str,
        status: LogoutDeliveryStatus,
        attempts: u32,
        next_attempt_at: i64,
        last_error: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, bool>;

    /// 是否还有在 `before` 之前就已过期、却没被清理的记录，供 web 进程判断清理任务有没有在别处运行；靠 TTL 自行过期的后端不用覆写。
    fn has_expired<'a>(&'a self, _before: i64) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    /// 清理已过期的授权码、令牌与设备码，以及完结满 7 天的登出投递（供后台 janitor 周期调用）。
    fn purge_expired<'a>(&'a self, before: i64) -> ProviderStoreFuture<'a, u64>;

    /// 单批清理，范围同 `purge_expired`（每张表至多删除 `batch_limit` 条），防止大表长事务锁表。
    fn purge_expired_batch<'a>(
        &'a self,
        before: i64,
        batch_limit: usize,
    ) -> ProviderStoreFuture<'a, u64> {
        let _ = batch_limit;
        self.purge_expired(before)
    }
}
