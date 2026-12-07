use crate::fly::account::AccountError;
use argon2::{Argon2, Params, PasswordHash, PasswordHasher as _, PasswordVerifier as _};
use std::sync::Arc;
use tokio::sync::Semaphore;

pub const MIN_PASSWORD_CHARS: usize = 12;
const MAX_PASSWORD_BYTES: usize = 256;
/// 缺省并发的上限：argon2 每次占 `m_cost`（缺省 19 MiB）内存与一个阻塞线程，核数再多也不放开到这之上。
const MAX_DEFAULT_CONCURRENCY: usize = 8;

/// 缺省的密码运算并发：可用核数，至少 1、至多 8。
pub(super) fn default_concurrency() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, MAX_DEFAULT_CONCURRENCY)
}

pub(super) struct Passwords {
    params: Params,
    min_chars: usize,
    /// argon2 每次占几十 MiB 内存与一个阻塞线程，并发上限防止登录洪峰拖垮进程。
    permits: Arc<Semaphore>,
}

impl Passwords {
    /// 只记参数与名额，不做任何 argon2 运算，可以在 async 上下文里调用。
    pub(super) fn new(params: Params, concurrency: usize) -> Self {
        Self {
            params,
            min_chars: MIN_PASSWORD_CHARS,
            permits: Arc::new(Semaphore::new(concurrency.max(1))),
        }
    }

    pub(super) fn with_params(self, params: Params) -> Self {
        Self { params, ..self }
    }

    pub(super) fn with_concurrency(self, concurrency: usize) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(concurrency.max(1))),
            ..self
        }
    }

    pub(super) fn with_min_chars(mut self, min_chars: usize) -> Self {
        self.min_chars = min_chars.max(1);
        self
    }

    pub(super) fn min_chars(&self) -> usize {
        self.min_chars
    }

    /// 长度不合要求的新密码按 `PasswordRejected` 拒绝，页面提示重新输入。
    pub(super) async fn hash(&self, password: &str) -> Result<String, AccountError> {
        if password.chars().count() < self.min_chars || password.len() > MAX_PASSWORD_BYTES {
            return Err(AccountError::PasswordRejected);
        }
        let (password, params) = (password.to_owned(), self.params.clone());
        self.blocking(move || hash_blocking(&params, &password))
            .await?
    }

    /// `hash` 为 `None` 时按当前参数把输入哈希一次并恒返回 false：与校验一个当前参数的哈希同成本，响应时间不泄露账户是否存在，也不必预先算占位哈希。
    pub(super) async fn verify(
        &self,
        password: &str,
        hash: Option<String>,
    ) -> Result<bool, AccountError> {
        if password.len() > MAX_PASSWORD_BYTES {
            return Ok(false);
        }
        let password = password.to_owned();
        let Some(hash) = hash else {
            let params = self.params.clone();
            self.blocking(move || hash_blocking(&params, &password))
                .await??;
            return Ok(false);
        };
        self.blocking(move || verify_blocking(&password, &hash))
            .await?
    }

    /// 已验过的密码在存储哈希的 m、t、p 与当前参数不同时按当前参数重新生成；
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
    use super::{default_concurrency, Passwords, MAX_DEFAULT_CONCURRENCY};
    use crate::fly::account::AccountError;
    use argon2::Params;

    /// 名额占满时哈希与校验立即返回 `Unavailable`，名额归还后照常运算；不存在的账户恒为 false。
    #[tokio::test]
    async fn a_full_hashing_quota_is_refused_at_once_and_recovers() {
        let params = Params::new(8, 1, 1, None).unwrap();
        let passwords = Passwords::new(params, 2);
        let held = passwords.permits.clone().try_acquire_many_owned(2).unwrap();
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
        let unknown = passwords.verify("correct horse battery", None).await;
        assert!(matches!(unknown, Ok(false)), "{unknown:?}");
    }

    /// 缺省并发随可用核数，落在 1 到 8 之间；构造器给 0 时按 1 个名额。
    #[test]
    fn the_default_concurrency_follows_the_cores_within_bounds() {
        let concurrency = default_concurrency();
        assert!(
            (1..=MAX_DEFAULT_CONCURRENCY).contains(&concurrency),
            "{concurrency}"
        );
        let passwords = Passwords::new(Params::default(), 0);
        assert_eq!(passwords.permits.available_permits(), 1);
    }
}
