mod memory;
#[cfg(any(
    feature = "auth-redis",
    all(feature = "auth-oauth-provider", feature = "redis")
))]
mod redis;
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth-oauth-provider", feature = "seaorm")
))]
mod sql;

pub use memory::MemoryOAuthProviderStore;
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

pub const DEFAULT_OAUTH_CLIENTS_TABLE: &str = "kxed_oauth_clients";
pub const DEFAULT_OAUTH_AUTH_CODES_TABLE: &str = "kxed_oauth_auth_codes";
pub const DEFAULT_OAUTH_TOKENS_TABLE: &str = "kxed_oauth_tokens";
pub const DEFAULT_OAUTH_CONSENTS_TABLE: &str = "kxed_oauth_consents";
pub const DEFAULT_OAUTH_DEVICE_CODES_TABLE: &str = "kxed_oauth_device_codes";
pub const DEFAULT_OAUTH_LOGOUT_DELIVERIES_TABLE: &str = "kxed_oauth_logout_deliveries";

/// SQL 物理表名配置（支持按统一前缀派生，隔离多实例或多租户数据）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthProviderTables {
    pub clients: String,
    pub auth_codes: String,
    pub tokens: String,
    pub consents: String,
    pub device_codes: String,
    pub logout_deliveries: String,
}

impl Default for OAuthProviderTables {
    fn default() -> Self {
        Self {
            clients: DEFAULT_OAUTH_CLIENTS_TABLE.to_owned(),
            auth_codes: DEFAULT_OAUTH_AUTH_CODES_TABLE.to_owned(),
            tokens: DEFAULT_OAUTH_TOKENS_TABLE.to_owned(),
            consents: DEFAULT_OAUTH_CONSENTS_TABLE.to_owned(),
            device_codes: DEFAULT_OAUTH_DEVICE_CODES_TABLE.to_owned(),
            logout_deliveries: DEFAULT_OAUTH_LOGOUT_DELIVERIES_TABLE.to_owned(),
        }
    }
}

impl OAuthProviderTables {
    /// 按统一前缀（如 `"hub"`）派生 6 张物理表名。
    pub fn with_prefix(prefix: &str) -> Result<Self, OAuthProviderError> {
        let prefix = prefix.trim().trim_end_matches('_');
        validate_sql_identifier(prefix)?;
        let tables = Self {
            clients: format!("{prefix}_oauth_clients"),
            auth_codes: format!("{prefix}_oauth_auth_codes"),
            tokens: format!("{prefix}_oauth_tokens"),
            consents: format!("{prefix}_oauth_consents"),
            device_codes: format!("{prefix}_oauth_device_codes"),
            logout_deliveries: format!("{prefix}_oauth_logout_deliveries"),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 校验全部 6 张物理表名是否为安全 ASCII SQL 标识符。
    pub fn validate(&self) -> Result<(), OAuthProviderError> {
        for name in [
            &self.clients,
            &self.auth_codes,
            &self.tokens,
            &self.consents,
            &self.device_codes,
            &self.logout_deliveries,
        ] {
            validate_sql_identifier(name)?;
        }
        Ok(())
    }
}

fn validate_sql_identifier(name: &str) -> Result<(), OAuthProviderError> {
    let valid = !name.is_empty()
        && name.len() <= 63
        && name
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !valid {
        return Err(OAuthProviderError::invalid_config(format!(
            "invalid SQL table identifier: {name:?}"
        )));
    }
    Ok(())
}

/// 原子消费授权码结果：区分正常单次消费、不存在/已过期与**重放攻击**。
#[derive(Clone, Debug)]
pub enum AuthCodeConsumeResult {
    Consumed(Box<StoredAuthCode>),
    Replayed {
        grant_id: String,
        client_id: String,
        subject: String,
    },
    Expired,
    NotFound,
}

/// 原子轮换 Refresh Token 结果：区分正常单次轮换、已撤销/过期与**旧令牌重放**。
#[derive(Clone, Debug)]
pub enum RefreshConsumeResult {
    Consumed(Box<StoredToken>),
    Replayed {
        family_id: String,
        client_id: String,
        subject: Option<String>,
    },
    Revoked,
    Expired,
    NotFound,
}

/// RFC 8628 设备码轮询状态转换结果。
#[derive(Clone, Debug)]
pub enum DevicePollResult {
    Approved(Box<StoredDeviceCode>),
    Pending,
    SlowDown { next_interval_secs: u64 },
    Denied,
    Expired,
    NotFound,
}

/// OAuth 2.1 / OIDC / Device Code 服务端持久化抽象 trait。
pub trait OAuthProviderStore: Send + Sync + 'static {
    /// 判断本实现是否仅限单进程内存（用于集群拓扑预检）。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 写入或更新客户端记录（静态配置同步或 RFC 7591 动态注册）。
    fn upsert_client<'a>(&'a self, client: StoredClient) -> ProviderStoreFuture<'a, ()>;

    /// 按 `client_id` 查找客户端。
    fn find_client<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredClient>>;

    /// 列出全部处于活跃状态且配置了 `backchannel_logout_uri` 的客户端（供离职/锁定与单点登出全量广播）。
    fn list_backchannel_logout_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 写入一次性授权码（仅存哈希）。
    fn save_auth_code<'a>(&'a self, code: StoredAuthCode) -> ProviderStoreFuture<'a, ()>;

    /// 原子单次消费授权码；二次消费返回 `Replayed` 并由调用方或存储层立即吊销同 `grant_id` 令牌。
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

    /// 查询主体在某会话或全局下仍活跃（或曾经授权过）且配置了 `backchannel_logout_uri` 的客户端 ID 集合。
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

    /// 更新 Back-Channel Logout 任务状态与下次重试时间。
    fn update_logout_delivery<'a>(
        &'a self,
        jti: &'a str,
        status: LogoutDeliveryStatus,
        attempts: u32,
        next_attempt_at: i64,
        last_error: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, ()>;

    /// 清理已过期的授权码、令牌与设备码记录（供后台 janitor 周期调用）。
    fn purge_expired<'a>(&'a self, before: i64) -> ProviderStoreFuture<'a, u64>;
}
