mod upgrade;

pub use upgrade::PasswordCheck;

use crate::auth::PasswordConfig;
use argon2::{
    Algorithm, Argon2, Params, PasswordHash, PasswordHasher as _, PasswordVerifier as _, Version,
};
use kxed_core::plugin::{PluginError, PluginTasks};
use kxed_core::{ExposeSecret, SecretString};
use std::fmt::{Display, Formatter};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{Semaphore, TryAcquireError};

/// 基于受管阻塞池与并发配额的 Argon2id 密码哈希生成与校验服务，在 `AuthPlugin` 启动后注册为应用状态。
#[derive(Clone)]
pub struct PasswordVerifier {
    inner: Arc<PasswordVerifierInner>,
}

struct PasswordVerifierInner {
    semaphore: Arc<Semaphore>,
    limits: PasswordLimits,
    hash_params: Params,
    tasks: PluginTasks,
    accepting: AtomicBool,
    active: AtomicUsize,
    /// 占位运算跟随最近一次真实校验的哈希参数，调高参数后无需额外维护常量。
    placeholder: Mutex<Params>,
}

#[derive(Clone, Copy)]
struct PasswordLimits {
    max_password_bytes: usize,
    max_hash_bytes: usize,
    max_memory_kib: u32,
    max_iterations: u32,
    max_parallelism: u32,
}

impl PasswordVerifier {
    pub(crate) fn new(config: PasswordConfig, tasks: PluginTasks) -> Result<Self, PluginError> {
        let hash_params = Params::new(
            config.hash_memory_kib,
            config.hash_iterations,
            config.hash_parallelism,
            None,
        )
        .map_err(|error| PluginError::config(format!("auth.password hash parameters: {error}")))?;
        Ok(Self {
            inner: Arc::new(PasswordVerifierInner {
                semaphore: Arc::new(Semaphore::new(config.max_concurrency)),
                limits: PasswordLimits {
                    max_password_bytes: config.max_password_bytes,
                    max_hash_bytes: config.max_hash_bytes,
                    max_memory_kib: config.max_memory_kib,
                    max_iterations: config.max_iterations,
                    max_parallelism: config.max_parallelism,
                },
                hash_params,
                tasks,
                accepting: AtomicBool::new(true),
                active: AtomicUsize::new(0),
                placeholder: Mutex::new(Params::default()),
            }),
        })
    }

    /// 按 `auth.password.hash_*` 参数在受管阻塞任务中生成 Argon2id PHC 哈希；并发槽满返回 `Busy`，停机后返回 `Unavailable`。
    pub async fn hash(&self, password: SecretString) -> Result<String, PasswordVerifyError> {
        if password.expose_secret().len() > self.inner.limits.max_password_bytes {
            return Err(PasswordVerifyError::InputTooLong);
        }
        let params = self.inner.hash_params.clone();
        self.blocking("argon2-password-hash", move |_| {
            Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
                .hash_password(password.expose_secret().as_bytes())
                .map(|hash| hash.to_string())
                .map_err(|_| PasswordVerifyError::Unavailable)
        })
        .await
    }

    /// 校验明文密码是否匹配已编码的 Argon2id PHC 哈希。
    pub async fn verify(
        &self,
        password: SecretString,
        encoded_hash: String,
    ) -> Result<bool, PasswordVerifyError> {
        self.verify_or_placeholder(password, Some(encoded_hash))
            .await
    }

    /// `None` 时按最近一次真实校验的参数（首次前取 Argon2 默认参数）执行等成本占位运算并返回 `false`，消除账户存在性侧信道。
    pub(crate) async fn verify_or_placeholder(
        &self,
        password: SecretString,
        encoded_hash: Option<String>,
    ) -> Result<bool, PasswordVerifyError> {
        if password.expose_secret().len() > self.inner.limits.max_password_bytes {
            return Err(PasswordVerifyError::InputTooLong);
        }
        if encoded_hash
            .as_ref()
            .is_some_and(|hash| hash.len() > self.inner.limits.max_hash_bytes)
        {
            return Err(PasswordVerifyError::HashRejected);
        }
        let limits = self.inner.limits;
        self.blocking(
            "argon2-password-verification",
            move |inner| match encoded_hash {
                Some(hash) => verify_blocking(password, hash, limits, &inner.placeholder),
                None => placeholder_blocking(password, inner.placeholder_params()),
            },
        )
        .await
    }

    /// 获取并发配额后在受管阻塞任务中运算；配额耗尽立即拒绝不排队，停机关闭后拒绝新运算。
    async fn blocking<T: Send + 'static>(
        &self,
        name: &'static str,
        work: impl FnOnce(&PasswordVerifierInner) -> Result<T, PasswordVerifyError> + Send + 'static,
    ) -> Result<T, PasswordVerifyError> {
        if !self.inner.accepting.load(Ordering::Acquire) {
            return Err(PasswordVerifyError::Unavailable);
        }
        let permit =
            self.inner
                .semaphore
                .clone()
                .try_acquire_owned()
                .map_err(|error| match error {
                    TryAcquireError::NoPermits => PasswordVerifyError::Busy,
                    TryAcquireError::Closed => PasswordVerifyError::Unavailable,
                })?;
        if !self.inner.accepting.load(Ordering::Acquire) {
            return Err(PasswordVerifyError::Unavailable);
        }
        let inner = self.inner.clone();
        self.inner
            .tasks
            .spawn_blocking(name, move || {
                let active = ActiveVerification::new(inner);
                let _permit = permit;
                work(&active.0)
            })
            .map_err(|error| match error {
                PluginError::Capacity(_) => PasswordVerifyError::Busy,
                _ => PasswordVerifyError::Unavailable,
            })?
            .await
            .map_err(|_| PasswordVerifyError::Unavailable)?
    }

    pub(crate) fn hash_params(&self) -> &Params {
        &self.inner.hash_params
    }

    pub(crate) fn close(&self) {
        self.inner.accepting.store(false, Ordering::Release);
        self.inner.semaphore.close();
    }

    #[cfg(test)]
    pub(crate) fn active_verifications(&self) -> usize {
        self.inner.active.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn placeholder_params(&self) -> Params {
        self.inner.placeholder_params()
    }
}

impl PasswordVerifierInner {
    fn placeholder_params(&self) -> Params {
        self.placeholder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct ActiveVerification(Arc<PasswordVerifierInner>);

impl ActiveVerification {
    fn new(inner: Arc<PasswordVerifierInner>) -> Self {
        inner.active.fetch_add(1, Ordering::AcqRel);
        Self(inner)
    }
}

impl Drop for ActiveVerification {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
    }
}

fn verify_blocking(
    password: SecretString,
    encoded_hash: String,
    limits: PasswordLimits,
    placeholder: &Mutex<Params>,
) -> Result<bool, PasswordVerifyError> {
    let parsed = PasswordHash::new(&encoded_hash).map_err(|_| PasswordVerifyError::HashRejected)?;
    if parsed.algorithm.as_str() != "argon2id" || parsed.version != Some(19) {
        return Err(PasswordVerifyError::HashRejected);
    }
    let params = Params::try_from(&parsed).map_err(|_| PasswordVerifyError::HashRejected)?;
    if params.m_cost() > limits.max_memory_kib
        || params.t_cost() > limits.max_iterations
        || params.p_cost() > limits.max_parallelism
    {
        return Err(PasswordVerifyError::HashRejected);
    }
    let verified = Argon2::default().verify_password(password.expose_secret().as_bytes(), &parsed);
    *placeholder.lock().unwrap_or_else(PoisonError::into_inner) = params;
    match verified {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(_) => Err(PasswordVerifyError::HashRejected),
    }
}

fn placeholder_blocking(
    password: SecretString,
    params: Params,
) -> Result<bool, PasswordVerifyError> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password.expose_secret().as_bytes())
        .map(|_| false)
        .map_err(|_| PasswordVerifyError::Unavailable)
}

/// 密码哈希生成与校验的错误类型。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordVerifyError {
    /// 明文密码字节数超出 `auth.password.max_password_bytes`。
    InputTooLong,
    /// 已存储的哈希格式非法、非 Argon2id v19 或工作因子超出配置的 `max_*` 边界。
    HashRejected,
    /// 密码运算并发名额或阻塞池容量已满。
    Busy,
    /// 密码校验池已关闭或内部运算不可用。
    Unavailable,
}

impl Display for PasswordVerifyError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InputTooLong => "password input exceeds the configured boundary",
            Self::HashRejected => "password hash is invalid or exceeds configured work limits",
            Self::Busy => "password verification capacity is exhausted",
            Self::Unavailable => "password verification is unavailable",
        })
    }
}

impl std::error::Error for PasswordVerifyError {}

/// 密码运算无副作用，容量不足或池关闭时原样重发安全；存储哈希不合法属服务端数据异常，对外返回固定 500 响应。
impl kxed_core::CallFailure for PasswordVerifyError {
    fn code(&self) -> &'static str {
        match self {
            Self::InputTooLong => "password_too_long",
            Self::HashRejected => "password_hash_rejected",
            Self::Busy => "password_busy",
            Self::Unavailable => "password_unavailable",
        }
    }

    fn class(&self) -> kxed_core::FailureClass {
        match self {
            Self::Busy | Self::Unavailable => kxed_core::FailureClass::NotExecuted,
            Self::InputTooLong | Self::HashRejected => kxed_core::FailureClass::Settled,
        }
    }
}

impl From<PasswordVerifyError> for kxed_core::AppErr {
    #[track_caller]
    fn from(error: PasswordVerifyError) -> Self {
        use kxed_core::{CallFailure, StatusCode};
        match error {
            PasswordVerifyError::HashRejected => kxed_core::AppErr::internal(error)
                .with_code(error.code())
                .with_failure(&error),
            PasswordVerifyError::InputTooLong => {
                kxed_core::call_failure_error_of(&error, StatusCode::BAD_REQUEST)
            }
            _ => kxed_core::call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE),
        }
    }
}

#[cfg(test)]
mod conversion_tests {
    use super::PasswordVerifyError;
    use kxed_core::{AppErr, CallFailure};

    #[test]
    fn converted_errors_keep_their_failure_class() {
        for error in [
            PasswordVerifyError::InputTooLong,
            PasswordVerifyError::HashRejected,
            PasswordVerifyError::Busy,
            PasswordVerifyError::Unavailable,
        ] {
            let verify = || -> Result<(), AppErr> { Err(error)? };
            let converted = verify().unwrap_err();
            assert_eq!(converted.class(), error.class(), "{error:?}");
            assert_eq!(
                converted.may_have_executed(),
                error.may_have_executed(),
                "{error:?}"
            );
        }
    }
}
