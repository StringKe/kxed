use argon2::{
    Algorithm, Argon2, Params, PasswordHash, PasswordHasher as _, PasswordVerifier as _, Version,
};
use kxed_core::plugin::{PluginError, PluginTasks};
use kxed_core::{ExposeSecret, SecretString};
use std::fmt::{Display, Formatter};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{Semaphore, TryAcquireError};

use crate::PasswordConfig;

/// 密码的 Argon2id 哈希生成（`hash`）与校验（`verify`），`AuthPlugin` start 后作为 state 提供。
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
    /// 占位运算跟随应用实际存的哈希参数，应用调高参数后不必同步改任何常量。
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
    /// 哈希参数已由 `PasswordConfig` 校验过在 Argon2 允许范围内。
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

    /// 注册与改密时生成 Argon2id PHC 哈希：参数取 `auth.password.hash_*`，与校验共用并发名额和受管阻塞 task，
    /// 名额满时返回 `Busy`、停机后返回 `Unavailable`，不在 async handler 里同步运算。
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

    pub async fn verify(
        &self,
        password: SecretString,
        encoded_hash: String,
    ) -> Result<bool, PasswordVerifyError> {
        self.verify_or_placeholder(password, Some(encoded_hash))
            .await
    }

    /// `None` 按最近一次校验的真实哈希参数做一次同成本的 Argon2id 运算并返回 false，容量拒绝与报错不随账户是否存在而变；
    /// 进程内第一次真实校验之前按 Argon2 缺省参数运算。登录经 `verify_and_upgrade` 使用它。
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

    /// 取并发名额后在受管阻塞 task 里运算；名额满即拒绝不排队，停机关闭后不再接新运算。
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

/// 生成一次同参数的哈希与校验一次成本相同，结果丢弃。
fn placeholder_blocking(
    password: SecretString,
    params: Params,
) -> Result<bool, PasswordVerifyError> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password.expose_secret().as_bytes())
        .map(|_| false)
        .map_err(|_| PasswordVerifyError::Unavailable)
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordVerifyError {
    InputTooLong,
    HashRejected,
    Busy,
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

/// 校验是纯计算，容量不足或校验池关闭时原样重发安全；存储的哈希不合法是服务端数据问题，响应体固定。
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
