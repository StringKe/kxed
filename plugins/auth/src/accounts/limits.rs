//! 账户表登录的失败计数，按 Fly `SeaOrmAccountService` 的两维做法：硬性额度按（用户名, 来源）计，
//! 账户维度满额后只拦本窗口内已在这个账户上用过放行机会的来源，外人从分散来源连错锁不住真实用户。
//! 键用 `|` 分隔：guard 名与 IP 都不含它，用户名放在最后，任何用户名都拼不出别的键。

use super::SeaOrmAccounts;
use kxed_core::AppErr;
use kxed_plugin_security::{RateLimitError, RateQuota};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// 同一来源对同一个已存在的用户名：60 秒内 5 次，满额 429 `rate_limited`，登录成功清零。
/// 不存在的用户名不按用户名计，改计入这个来源共用的同样 5 次，随机用户名撑不大计数表。
pub const LOGIN_QUOTA: RateQuota = RateQuota::per("auth-login", 5, Duration::from_secs(60), 5);

/// 全部来源对同一账户：300 秒内 50 次。满额时不整体拒绝，每个来源每 300 秒仍放行一次，同时写 warn 并计入
/// `kxed_auth_login_limit_saturated_total`；登录成功清零。
pub const ACCOUNT_LOGIN_QUOTA: RateQuota =
    RateQuota::per("auth-login-account", 50, Duration::from_secs(300), 50);

const UNKNOWN_USER_QUOTA: RateQuota =
    RateQuota::per("auth-login-unknown", 5, Duration::from_secs(60), 5);
const SATURATED_PASS_QUOTA: RateQuota =
    RateQuota::per("auth-login-saturated", 1, Duration::from_secs(300), 1);

/// `None` 是没有 HTTP 请求的上下文（Task、命令），这些调用共用一个来源。
fn source_label(source: Option<IpAddr>) -> String {
    source.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string())
}

impl SeaOrmAccounts {
    /// 查到账户行之前只知道用户名是否存在：存在时按（用户名, 来源）计，返回清零时要用的键。
    pub(super) async fn admit_name(&self, username: &str) -> Result<String, AppErr> {
        let key = format!("{}|{}|{username}", self.guard, source_label(self.source));
        self.limiter.check(&LOGIN_QUOTA, &key).await?;
        Ok(key)
    }

    pub(super) async fn admit_unknown(&self) -> Result<(), AppErr> {
        let key = format!("{}|{}", self.guard, source_label(self.source));
        Ok(self.limiter.check(&UNKNOWN_USER_QUOTA, &key).await?)
    }

    /// 账户维度满额时只放行这个来源本窗口内的第一次尝试。
    pub(super) async fn admit_account(&self, id: i64) -> Result<String, AppErr> {
        let key = format!("{}|{id}", self.guard);
        match self.limiter.check(&ACCOUNT_LOGIN_QUOTA, &key).await {
            Err(RateLimitError::Limited { .. }) => {
                saturated(&key);
                let pass = format!("{}|{}|{id}", self.guard, source_label(self.source));
                self.limiter.check(&SATURATED_PASS_QUOTA, &pass).await?;
                Ok(key)
            }
            other => other.map(|()| key).map_err(AppErr::from),
        }
    }

    /// 密码已验过：清零失败时额度照常按时间补回，这次登录仍然成立。
    pub(super) async fn forgive(&self, keys: [(&RateQuota, &str); 2]) {
        for (quota, key) in keys {
            if let Err(error) = self.limiter.clear(quota, key).await {
                tracing::warn!(%error, "login failure count was not cleared");
            }
        }
    }
}

/// 分散来源撞满账户额度时每个请求都走到这里：每次计数，warn 每进程每 60 秒至多一条，`suppressed` 是其间省略的条数。
fn saturated(bucket: &str) {
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;
    static ANCHOR: OnceLock<Instant> = OnceLock::new();
    static NEXT_LOG: AtomicU64 = AtomicU64::new(0);
    static SUPPRESSED: AtomicU64 = AtomicU64::new(0);
    static TURN: Mutex<()> = Mutex::new(());
    crate::metrics::record_login_limit_saturated();
    let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
    let due = || now >= NEXT_LOG.load(Ordering::Acquire);
    if due() {
        let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if due() {
            let suppressed = SUPPRESSED.swap(0, Ordering::AcqRel);
            NEXT_LOG.store(now + 60, Ordering::Release);
            tracing::warn!(
                bucket,
                limit = ACCOUNT_LOGIN_QUOTA.burst(),
                suppressed,
                "account-wide login failures reached the limit; each source is admitted once per window"
            );
            return;
        }
    }
    SUPPRESSED.fetch_add(1, Ordering::AcqRel);
}
