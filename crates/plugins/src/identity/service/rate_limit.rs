//! 分层防暴破限流器：IP 与 `IP+identifier` 优先拦攻击源，`user_id` 阶梯退避防锁死 DoS，含游客建号 IP 限流。

use crate::identity::error::IdentityError;
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Default)]
struct LimiterState {
    ip_hits: HashMap<String, VecDeque<Instant>>,
    pair_hits: HashMap<String, VecDeque<Instant>>,
    user_backoff: HashMap<i64, UserBackoff>,
    guest_ip_hits: HashMap<String, VecDeque<Instant>>,
}

#[derive(Clone, Copy)]
struct UserBackoff {
    consecutive_failures: u32,
    blocked_until: Instant,
}

/// 分层身份限流器（优先拦截攻击源，对主体采用阶梯退避而非纯单维永久锁死）。
#[derive(Clone, Default)]
pub struct IdentityRateLimiter {
    state: Arc<Mutex<LimiterState>>,
}

impl IdentityRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 归一化客户端 IP 桶键（IPv6 自动按 `/64` 前缀归并防地址旋转绕过）。
    pub fn normalize_ip_bucket(ip: IpAddr) -> String {
        match ip {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => {
                let segs = v6.segments();
                format!(
                    "{:x}:{:x}:{:x}:{:x}::/64",
                    segs[0], segs[1], segs[2], segs[3]
                )
            }
        }
    }

    /// 校验并记录登录/注册尝试前配额（IP: 60/5min，`IP+identifier`: 10/5min）。
    pub fn check_login_attempt(
        &self,
        ip: Option<IpAddr>,
        scope_identifier: &str,
        user_id: Option<i64>,
    ) -> Result<(), IdentityError> {
        count_account_backoff(0);
        let now = kxed_core::clock::instant();
        let window = Duration::from_secs(300);
        let mut guard = self.state.lock();
        if let Some(addr) = ip {
            let ip_key = Self::normalize_ip_bucket(addr);
            check_sliding_window(&mut guard.ip_hits, &ip_key, 60, window, now)?;
            let pair_key = format!("{ip_key}|{scope_identifier}");
            check_sliding_window(&mut guard.pair_hits, &pair_key, 10, window, now)?;
        }
        if let Some(uid) = user_id
            && let Some(backoff) = guard.user_backoff.get(&uid)
            && now < backoff.blocked_until
        {
            let wait = backoff
                .blocked_until
                .saturating_duration_since(now)
                .as_secs()
                .max(1);
            return Err(IdentityError::RateLimited {
                retry_after_secs: wait,
            });
        }
        Ok(())
    }

    /// 记录一次主体级认证失败，按 5 次后阶梯退避（2s/4s/8s/... 最大 300s），防账号锁死 DoS。
    pub fn record_user_failure(&self, user_id: i64) {
        let now = kxed_core::clock::instant();
        let mut guard = self.state.lock();
        let entry = guard.user_backoff.entry(user_id).or_insert(UserBackoff {
            consecutive_failures: 0,
            blocked_until: now,
        });
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        if entry.consecutive_failures >= 5 {
            let exp = (entry.consecutive_failures - 5).min(8);
            let secs = (2u64 << exp).min(300);
            entry.blocked_until = now + Duration::from_secs(secs);
            count_account_backoff(1);
            tracing::warn!(user_id, "identity account login backoff reached the limit");
        }
    }

    /// 认证成功后清除该主体的阶梯退避计数。
    pub fn clear_user_failures(&self, user_id: i64) {
        self.state.lock().user_backoff.remove(&user_id);
    }

    /// 游客惰性建号 IP 限流（防爬虫短时间灌爆垃圾 `guest` 行）。
    pub fn check_guest_creation(
        &self,
        ip: Option<IpAddr>,
        max_per_min: u32,
    ) -> Result<(), IdentityError> {
        if max_per_min == 0 {
            return Ok(());
        }
        let Some(addr) = ip else {
            return Ok(());
        };
        let now = kxed_core::clock::instant();
        let key = Self::normalize_ip_bucket(addr);
        let mut guard = self.state.lock();
        check_sliding_window(
            &mut guard.guest_ip_hits,
            &key,
            max_per_min as usize,
            Duration::from_secs(60),
            now,
        )
    }
}

/// 账户退避触顶计数，传 0 只登记零值序列。recorder 在插件启动期才安装，零值要在请求路径上登记。
fn count_account_backoff(hits: u64) {
    #[cfg(feature = "seaorm")]
    metrics::counter!("kxed_identity_login_limit_saturation_total", "limit" => "account")
        .increment(hits);
    let _ = hits;
}

fn check_sliding_window(
    map: &mut HashMap<String, VecDeque<Instant>>,
    key: &str,
    limit: usize,
    window: Duration,
    now: Instant,
) -> Result<(), IdentityError> {
    let queue = map.entry(key.to_owned()).or_default();
    while let Some(&front) = queue.front() {
        if now.saturating_duration_since(front) >= window {
            queue.pop_front();
        } else {
            break;
        }
    }
    if queue.len() >= limit {
        let retry_after = queue
            .front()
            .map(|&f| {
                window
                    .saturating_sub(now.saturating_duration_since(f))
                    .as_secs()
                    .max(1)
            })
            .unwrap_or(window.as_secs().max(1));
        return Err(IdentityError::RateLimited {
            retry_after_secs: retry_after,
        });
    }
    queue.push_back(now);
    Ok(())
}
