use super::random_bytes;
use crate::account::AccountError;
use argon2::{Argon2, Params, PasswordHash, PasswordHasher as _, PasswordVerifier as _};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// argon2 每次占几十 MiB 内存与一个阻塞线程，并发上限防止登录洪峰拖垮进程。
const MAX_CONCURRENT_HASHES: usize = 4;
pub const MIN_PASSWORD_CHARS: usize = 12;
const MAX_PASSWORD_BYTES: usize = 256;

pub(super) struct Passwords {
    params: Params,
    permits: Arc<Semaphore>,
    /// 用户名不存在时也做一次同成本校验，响应时间不泄露账户是否存在。
    dummy: String,
}

impl Passwords {
    pub(super) fn new(params: Params) -> Result<Self, AccountError> {
        let filler = random_bytes::<16>().ok_or(AccountError::Unavailable)?;
        let dummy = hash_blocking(&params, &const_hex::encode(filler))?;
        Ok(Self {
            params,
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT_HASHES)),
            dummy,
        })
    }

    /// 长度不合要求的新密码按 `PasswordRejected` 拒绝，页面提示重新输入。
    pub(super) async fn hash(&self, password: &str) -> Result<String, AccountError> {
        if password.chars().count() < MIN_PASSWORD_CHARS || password.len() > MAX_PASSWORD_BYTES {
            return Err(AccountError::PasswordRejected);
        }
        let (password, params) = (password.to_owned(), self.params.clone());
        self.blocking(move || hash_blocking(&params, &password))
            .await?
    }

    /// `hash` 为 `None` 时校验占位哈希并恒返回 false。
    pub(super) async fn verify(
        &self,
        password: &str,
        hash: Option<String>,
    ) -> Result<bool, AccountError> {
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

    /// 已验过的密码在存储哈希的 m、t、p 与当前参数不同时按当前参数重新生成，对应 Laravel 的 rehash_on_login；
    /// 生成失败返回 `None`，这次登录照常成立，下次登录再升级。
    pub(super) async fn upgrade(&self, password: &str, stored: &str) -> Option<String> {
        if !stale(stored, &self.params) {
            return None;
        }
        let (password, params) = (password.to_owned(), self.params.clone());
        self.blocking(move || hash_blocking(&params, &password))
            .await
            .ok()?
            .ok()
    }

    /// 名额满时直接返回 `Unavailable` 不排队，与 auth 的 `PasswordVerifier` 一致：撞库洪峰不会让请求堆在信号量上占住 HTTP 名额。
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

fn hash_blocking(params: &Params, password: &str) -> Result<String, AccountError> {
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

/// 调低参数同样算过时，写回后全部账户收敛到同一成本；解析失败交给校验去拒绝。
fn stale(hash: &str, current: &Params) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Params::try_from(&parsed).is_ok_and(|stored| {
        stored.m_cost() != current.m_cost()
            || stored.t_cost() != current.t_cost()
            || stored.p_cost() != current.p_cost()
    })
}

/// 校验成本取哈希串里记录的参数，换了 `password_params` 之后旧哈希先按旧参数校验，登录成功时再升级。
fn verify_blocking(password: &str, hash: &str) -> Result<bool, AccountError> {
    match Argon2::default().verify_password(password.as_bytes(), hash) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(_) => Err(AccountError::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::{Passwords, MAX_CONCURRENT_HASHES};
    use crate::account::AccountError;
    use argon2::Params;

    /// 名额占满时哈希与校验立即返回 `Unavailable`，名额归还后照常运算。
    #[tokio::test]
    async fn a_full_hashing_quota_is_refused_at_once_and_recovers() {
        let params = Params::new(8, 1, 1, None).unwrap();
        let passwords = Passwords::new(params).unwrap();
        let held = passwords
            .permits
            .clone()
            .try_acquire_many_owned(MAX_CONCURRENT_HASHES as u32)
            .unwrap();
        let refused = passwords.hash("correct horse battery").await;
        assert!(
            matches!(refused, Err(AccountError::Unavailable)),
            "{refused:?}"
        );
        let refused = passwords.verify("correct horse battery", None).await;
        assert!(
            matches!(refused, Err(AccountError::Unavailable)),
            "{refused:?}"
        );
        drop(held);
        let hash = passwords.hash("correct horse battery").await.unwrap();
        let verified = passwords.verify("correct horse battery", Some(hash)).await;
        assert!(matches!(verified, Ok(true)), "{verified:?}");
    }
}
