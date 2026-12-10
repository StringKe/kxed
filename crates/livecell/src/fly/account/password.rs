use super::AccountError;
use argon2::{Argon2, PasswordHash, PasswordHasher as _, PasswordVerifier as _};
use std::fmt;
use std::sync::Arc;
use tokio::sync::Semaphore;

pub use argon2::Params as PasswordParams;

/// 缺省密码最短字符数。
pub const MIN_PASSWORD_CHARS: usize = 12;
/// 密码最大字节数上限（避免超长输入拖慢哈希）。
pub const MAX_PASSWORD_BYTES: usize = 256;
/// 缺省密码运算并发上限：argon2 每次占 `m_cost`（缺省 19 MiB）内存与一个阻塞线程。
const MAX_DEFAULT_CONCURRENCY: usize = 8;

/// 缺省密码运算并发：可用核数，至少 1、至多 8。
pub fn default_password_concurrency() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, MAX_DEFAULT_CONCURRENCY)
}

/// 基于 Argon2id + 并发信号量 + 常量时间校验的密码哈希器，零表耦合。
#[derive(Clone)]
pub struct PasswordHasher {
    params: PasswordParams,
    min_chars: usize,
    pub(super) permits: Arc<Semaphore>,
}

impl fmt::Debug for PasswordHasher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PasswordHasher")
            .field("min_chars", &self.min_chars)
            .field("available_permits", &self.permits.available_permits())
            .finish()
    }
}

impl Default for PasswordHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl PasswordHasher {
    /// 使用默认 Argon2id 参数、默认并发度（1..=8）与默认最短长度（12 字符）构造。
    pub fn new() -> Self {
        Self::with_params_and_concurrency(PasswordParams::default(), default_password_concurrency())
    }

    /// 按指定 Argon2id 参数与并发度构造（0 按 1 计）；不做任何 argon2 运算，可在 async 上下文直接调用。
    pub fn with_params_and_concurrency(params: PasswordParams, concurrency: usize) -> Self {
        Self {
            params,
            min_chars: MIN_PASSWORD_CHARS,
            permits: Arc::new(Semaphore::new(concurrency.max(1))),
        }
    }

    pub fn with_params(mut self, params: PasswordParams) -> Self {
        self.params = params;
        self
    }

    pub fn with_concurrency(mut self, concurrency: usize) -> Self {
        self.permits = Arc::new(Semaphore::new(concurrency.max(1)));
        self
    }

    /// 设置新密码最短字符数（传入 0 按 1 计）。
    pub fn with_min_chars(mut self, min_chars: usize) -> Self {
        self.min_chars = min_chars.max(1);
        self
    }

    pub fn min_chars(&self) -> usize {
        self.min_chars
    }

    /// 对新密码进行 Argon2id 哈希；不满足最短字符数或超过最大字节数时返回 `PasswordRejected`。
    pub async fn hash(&self, password: &str) -> Result<String, AccountError> {
        if password.chars().count() < self.min_chars || password.len() > MAX_PASSWORD_BYTES {
            return Err(AccountError::PasswordRejected);
        }
        let (password, params) = (password.to_owned(), self.params.clone());
        self.blocking(move || hash_blocking(&params, &password))
            .await?
    }

    /// 常量时间校验密码。`hash` 为 `None` 时按当前参数执行一次等成本虚拟哈希并恒返回 `Ok(false)`，避免通过耗时泄露账户是否存在。
    pub async fn verify(&self, password: &str, hash: Option<&str>) -> Result<bool, AccountError> {
        if password.len() > MAX_PASSWORD_BYTES {
            return Ok(false);
        }
        let password = password.to_owned();
        let Some(hash) = hash.map(str::to_owned) else {
            let params = self.params.clone();
            self.blocking(move || hash_blocking(&params, &password))
                .await??;
            return Ok(false);
        };
        self.blocking(move || verify_blocking(&password, &hash))
            .await?
    }

    /// 判断已存储的哈希串是否需要按当前 Argon2id 参数重新哈希。
    pub fn needs_rehash(&self, stored: &str) -> bool {
        stale(stored, &self.params)
    }

    /// 已验过的密码在存储哈希的 m、t、p 与当前参数不同时按当前参数重新生成；生成失败返回 `None`。
    pub async fn upgrade(&self, password: &str, stored: &str) -> Option<String> {
        if !self.needs_rehash(stored) {
            return None;
        }
        let (password, params) = (password.to_owned(), self.params.clone());
        self.blocking(move || hash_blocking(&params, &password))
            .await
            .ok()?
            .ok()
    }

    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, AccountError> {
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| AccountError::Unavailable)?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work()
        })
        .await
        .map_err(|_| AccountError::Unavailable)
    }
}

fn hash_blocking(params: &PasswordParams, password: &str) -> Result<String, AccountError> {
    let hasher = Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        params.clone(),
    );
    let hash: PasswordHash = hasher
        .hash_password(password.as_bytes())
        .map_err(|_| AccountError::Unavailable)?;
    Ok(hash.to_string())
}

fn stale(hash: &str, current: &PasswordParams) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    PasswordParams::try_from(&parsed).is_ok_and(|stored| {
        stored.m_cost() != current.m_cost()
            || stored.t_cost() != current.t_cost()
            || stored.p_cost() != current.p_cost()
    })
}

fn verify_blocking(password: &str, hash: &str) -> Result<bool, AccountError> {
    match Argon2::default().verify_password(password.as_bytes(), hash) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(_) => Err(AccountError::Unavailable),
    }
}
