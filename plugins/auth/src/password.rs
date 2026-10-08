use argon2::{Argon2, Params, PasswordHash, PasswordVerifier as _};
use kxed_core::plugin::{PluginError, PluginTasks};
use kxed_core::{ExposeSecret, SecretString};
use std::fmt::{Display, Formatter};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::{Semaphore, TryAcquireError};

use crate::PasswordConfig;

#[derive(Clone)]
pub struct PasswordVerifier {
    inner: Arc<PasswordVerifierInner>,
}

struct PasswordVerifierInner {
    semaphore: Arc<Semaphore>,
    limits: PasswordLimits,
    tasks: PluginTasks,
    accepting: AtomicBool,
    active: AtomicUsize,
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
    pub(crate) fn new(config: PasswordConfig, tasks: PluginTasks) -> Self {
        Self {
            inner: Arc::new(PasswordVerifierInner {
                semaphore: Arc::new(Semaphore::new(config.max_concurrency)),
                limits: PasswordLimits {
                    max_password_bytes: config.max_password_bytes,
                    max_hash_bytes: config.max_hash_bytes,
                    max_memory_kib: config.max_memory_kib,
                    max_iterations: config.max_iterations,
                    max_parallelism: config.max_parallelism,
                },
                tasks,
                accepting: AtomicBool::new(true),
                active: AtomicUsize::new(0),
            }),
        }
    }

    pub async fn verify(
        &self,
        password: SecretString,
        encoded_hash: String,
    ) -> Result<bool, PasswordVerifyError> {
        if password.expose_secret().len() > self.inner.limits.max_password_bytes {
            return Err(PasswordVerifyError::InputTooLong);
        }
        if encoded_hash.len() > self.inner.limits.max_hash_bytes {
            return Err(PasswordVerifyError::HashRejected);
        }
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
        let limits = self.inner.limits;
        let active = ActiveVerification::new(self.inner.clone());
        self.inner
            .tasks
            .spawn_blocking("argon2-password-verification", move || {
                let _active = active;
                let _permit = permit;
                verify_blocking(password, encoded_hash, limits)
            })
            .map_err(|error| match error {
                PluginError::Capacity(_) => PasswordVerifyError::Busy,
                _ => PasswordVerifyError::Unavailable,
            })?
            .await
            .map_err(|_| PasswordVerifyError::Unavailable)?
    }

    pub(crate) fn close(&self) {
        self.inner.accepting.store(false, Ordering::Release);
        self.inner.semaphore.close();
    }

    #[cfg(test)]
    pub(crate) fn active_verifications(&self) -> usize {
        self.inner.active.load(Ordering::Acquire)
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
    match Argon2::default().verify_password(password.expose_secret().as_bytes(), &parsed) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(_) => Err(PasswordVerifyError::HashRejected),
    }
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
                kxed_core::app_err_of(&error, StatusCode::BAD_REQUEST)
            }
            _ => kxed_core::app_err_of(&error, StatusCode::SERVICE_UNAVAILABLE),
        }
    }
}

#[cfg(test)]
mod conversion_tests {
    use super::PasswordVerifyError;
    use kxed_core::{AppErr, CallFailure};

    #[test]
    fn converted_errors_keep_the_persistent_retry_class() {
        for error in [
            PasswordVerifyError::InputTooLong,
            PasswordVerifyError::HashRejected,
            PasswordVerifyError::Busy,
            PasswordVerifyError::Unavailable,
        ] {
            let verify = || -> Result<(), AppErr> { Err(error)? };
            let converted = verify().unwrap_err();
            assert_eq!(converted.retry_class(), error.retry_class(), "{error:?}");
            assert_eq!(
                converted.may_have_executed(),
                error.may_have_executed(),
                "{error:?}"
            );
        }
    }
}
