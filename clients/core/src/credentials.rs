//! 全平台安全凭据抽象：macOS/iOS Keychain、Windows Credential Manager、Linux Secret Service 与 Android Keystore SPI。
//! 安全存储不可用时直接返回 503 `authentication_unavailable`，严禁降级写入明文本地文件。

use keyring_core::{CredentialStore, Entry, Error};
use kxed_core::{AppErr, SecretString, StatusCode};
use std::sync::{Arc, RwLock};

const ACCOUNT: &str = "kxed-remote-token";

/// 平台级安全存储 SPI（供 Android Keystore / EncryptedSharedPreferences 或 Linux Secret Service 接入）。
pub trait SecureCredentialSpi: Send + Sync + 'static {
    fn load(&self, service: &str, account: &str) -> Result<Option<SecretString>, AppErr>;
    fn save(&self, service: &str, account: &str, token: &str) -> Result<(), AppErr>;
    fn delete(&self, service: &str, account: &str) -> Result<(), AppErr>;
}

static REGISTERED_SPI: RwLock<Option<Arc<dyn SecureCredentialSpi>>> = RwLock::new(None);

/// 注册全局平台凭据 SPI（如 Android 启动时注入 Keystore + EncryptedSharedPreferences 后端，或 Linux Secret Service）。
pub fn register_platform_spi(spi: Arc<dyn SecureCredentialSpi>) {
    *REGISTERED_SPI
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(spi);
}

#[derive(Clone)]
enum Backend {
    Keyring(Arc<CredentialStore>),
    Spi(Arc<dyn SecureCredentialSpi>),
}

#[derive(Clone)]
pub struct Keychain {
    backend: Backend,
    service: Arc<str>,
}

impl Keychain {
    /// `service` 使用应用的 bundle identifier，不同应用的 token 互不可见。
    pub fn system(service: &str) -> Result<Self, AppErr> {
        if let Some(spi) = REGISTERED_SPI
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
        {
            return Ok(Self::with_spi(spi, service));
        }
        Ok(Self::with_store(
            platform_store().map_err(unavailable)?,
            service,
        ))
    }

    /// 测试与自定义 `keyring_core::CredentialStore` 用；生产路径用 [`Keychain::system`]。
    pub fn with_store(store: Arc<CredentialStore>, service: &str) -> Self {
        Self {
            backend: Backend::Keyring(store),
            service: Arc::from(service),
        }
    }

    /// 使用平台安全凭据 SPI（例如 Android Keystore / Linux Secret Service 适配层）。
    pub fn with_spi(spi: Arc<dyn SecureCredentialSpi>, service: &str) -> Self {
        Self {
            backend: Backend::Spi(spi),
            service: Arc::from(service),
        }
    }

    fn entry(&self, store: &Arc<CredentialStore>) -> Result<Entry, AppErr> {
        store
            .build(&self.service, ACCOUNT, None)
            .map_err(unavailable)
    }

    pub fn load(&self) -> Result<Option<SecretString>, AppErr> {
        match &self.backend {
            Backend::Keyring(store) => match self.entry(store)?.get_password() {
                Ok(token) => Ok(Some(SecretString::from(token))),
                Err(Error::NoEntry) => Ok(None),
                Err(error) => Err(unavailable(error)),
            },
            Backend::Spi(spi) => spi.load(&self.service, ACCOUNT),
        }
    }

    pub fn save(&self, token: &str) -> Result<(), AppErr> {
        match &self.backend {
            Backend::Keyring(store) => self.entry(store)?.set_password(token).map_err(unavailable),
            Backend::Spi(spi) => spi.save(&self.service, ACCOUNT, token),
        }
    }

    pub fn delete(&self) -> Result<(), AppErr> {
        match &self.backend {
            Backend::Keyring(store) => match self.entry(store)?.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(error) => Err(unavailable(error)),
            },
            Backend::Spi(spi) => spi.delete(&self.service, ACCOUNT),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn platform_store() -> keyring_core::Result<Arc<CredentialStore>> {
    Ok(apple_native_keyring_store::keychain::Store::new()?)
}

#[cfg(windows)]
fn platform_store() -> keyring_core::Result<Arc<CredentialStore>> {
    Ok(windows_native_keyring_store::Store::new()?)
}

#[cfg(not(any(target_os = "macos", target_os = "ios", windows)))]
fn platform_store() -> keyring_core::Result<Arc<CredentialStore>> {
    Err(Error::NotSupportedByStore(
        "no platform Secret Service / Keystore SPI is registered; plaintext fallback is forbidden"
            .to_owned(),
    ))
}

pub fn unavailable(error: impl std::fmt::Display) -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("the system credential store is unavailable: {error}"),
    )
    .with_code("authentication_unavailable")
}
