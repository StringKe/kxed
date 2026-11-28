//! 登录 token 只存在系统钥匙串里：macOS Keychain、Windows Credential Manager。钥匙串不可用时登录失败，不退回明文文件。

use keyring_core::{CredentialStore, Entry, Error};
use kxed_core::{AppErr, SecretString, StatusCode};
use std::sync::Arc;

const ACCOUNT: &str = "kxed-remote-token";

#[derive(Clone)]
pub struct Keychain {
    store: Arc<CredentialStore>,
    service: Arc<str>,
}

impl Keychain {
    /// `service` 用应用的 bundle identifier，不同应用的 token 互不可见。
    pub fn system(service: &str) -> Result<Self, AppErr> {
        Ok(Self::with_store(
            platform_store().map_err(unavailable)?,
            service,
        ))
    }

    /// 测试与自定义存储用；生产路径用 [`Keychain::system`]。
    pub fn with_store(store: Arc<CredentialStore>, service: &str) -> Self {
        Self {
            store,
            service: Arc::from(service),
        }
    }

    fn entry(&self) -> Result<Entry, AppErr> {
        self.store
            .build(&self.service, ACCOUNT, None)
            .map_err(unavailable)
    }

    pub fn load(&self) -> Result<Option<SecretString>, AppErr> {
        match self.entry()?.get_password() {
            Ok(token) => Ok(Some(SecretString::from(token))),
            Err(Error::NoEntry) => Ok(None),
            Err(error) => Err(unavailable(error)),
        }
    }

    pub fn save(&self, token: &str) -> Result<(), AppErr> {
        self.entry()?.set_password(token).map_err(unavailable)
    }

    pub fn delete(&self) -> Result<(), AppErr> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(unavailable(error)),
        }
    }
}

#[cfg(target_os = "macos")]
fn platform_store() -> keyring_core::Result<Arc<CredentialStore>> {
    Ok(apple_native_keyring_store::keychain::Store::new()?)
}

#[cfg(windows)]
fn platform_store() -> keyring_core::Result<Arc<CredentialStore>> {
    Ok(windows_native_keyring_store::Store::new()?)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn platform_store() -> keyring_core::Result<Arc<CredentialStore>> {
    Err(Error::NotSupportedByStore(
        "kxed-tauri supports the macOS and Windows keychains only".to_owned(),
    ))
}

fn unavailable(error: Error) -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("the system keychain is unavailable: {error}"),
    )
    .with_code("authentication_unavailable")
}
