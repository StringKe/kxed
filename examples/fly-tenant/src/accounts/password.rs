use kxed::plugins::auth::argon2::{
    self, Argon2, PasswordHash, PasswordHasher as _, PasswordVerifier as _,
};
use kxed::plugins::livecell::fly::account::AccountError;
use kxed::tokio::sync::Semaphore;
use std::sync::Arc;

/// argon2 每次占几十 MiB 内存与一个阻塞线程，并发上限防止登录洪峰拖垮进程。
const MAX_CONCURRENT_HASHES: usize = 4;
pub const MIN_PASSWORD_CHARS: usize = 12;
const MAX_PASSWORD_BYTES: usize = 256;

pub struct Passwords {
    permits: Arc<Semaphore>,
    /// 用户名不存在时也做一次同成本校验，响应时间不泄露账户是否存在。
    dummy: String,
}

impl Passwords {
    pub fn new() -> Result<Self, AccountError> {
        let filler = crate::db::random_bytes::<16>().ok_or(AccountError::Unavailable)?;
        Ok(Self {
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT_HASHES)),
            dummy: hash_blocking(&const_hex::encode(filler))?,
        })
    }

    pub async fn hash(&self, password: &str) -> Result<String, AccountError> {
        if password.chars().count() < MIN_PASSWORD_CHARS || password.len() > MAX_PASSWORD_BYTES {
            return Err(AccountError::Conflict);
        }
        let password = password.to_owned();
        self.blocking(move || hash_blocking(&password)).await?
    }

    /// `hash` 为 `None` 时校验占位哈希并恒返回 false。
    pub async fn verify(&self, password: &str, hash: Option<String>) -> Result<bool, AccountError> {
        if password.len() > MAX_PASSWORD_BYTES {
            return Ok(false);
        }
        let known = hash.is_some();
        let hash = hash.unwrap_or_else(|| self.dummy.clone());
        let password = password.to_owned();
        let matched = self
            .blocking(move || verify_blocking(&password, &hash))
            .await??;
        Ok(known && matched)
    }

    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, AccountError> {
        let permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AccountError::Unavailable)?;
        kxed::tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work()
        })
        .await
        .map_err(|_| AccountError::Unavailable)
    }
}

pub fn hash_blocking(password: &str) -> Result<String, AccountError> {
    let hash: PasswordHash = hasher()
        .hash_password(password.as_bytes())
        .map_err(|_| AccountError::Unavailable)?;
    Ok(hash.to_string())
}

#[cfg(not(test))]
fn hasher() -> Argon2<'static> {
    Argon2::default()
}

/// 限流用例要连续失败几十次，默认参数在 debug 构建下每次要一秒以上。校验成本随哈希串里记录的参数走，
/// 因此只需在生成哈希时换参数。
#[cfg(test)]
fn hasher() -> Argon2<'static> {
    let params = argon2::Params::new(8, 1, 1, None).expect("minimal argon2 parameters");
    Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
}

fn verify_blocking(password: &str, hash: &str) -> Result<bool, AccountError> {
    match Argon2::default().verify_password(password.as_bytes(), hash) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(_) => Err(AccountError::Unavailable),
    }
}
