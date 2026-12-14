//! `HostCapability` 轻量原生能力 SPI：将文件系统、通知、剪贴板、生物识别等原生能力与业务 Procedure 解耦。

use kxed_core::{AppErr, StatusCode};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

pub trait HostCapabilityProvider: Send + Sync {
    fn capability_name(&self) -> &str;

    fn invoke<'a>(
        &'a self,
        action: &'a str,
        payload: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, AppErr>> + Send + 'a>>;
}

#[derive(Clone, Default)]
pub struct HostCapabilityRegistry {
    providers: Arc<RwLock<BTreeMap<String, Arc<dyn HostCapabilityProvider>>>>,
}

impl HostCapabilityRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, provider: Arc<dyn HostCapabilityProvider>) {
        let name = provider.capability_name().to_owned();
        self.providers
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(name, provider);
    }

    pub fn has(&self, capability: &str) -> bool {
        self.providers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(capability)
    }

    pub fn list(&self) -> Vec<String> {
        self.providers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    pub async fn invoke(
        &self,
        capability: &str,
        action: &str,
        payload: Value,
    ) -> Result<Value, AppErr> {
        let provider = self
            .providers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(capability)
            .cloned()
            .ok_or_else(|| {
                AppErr::new(
                    StatusCode::NOT_IMPLEMENTED,
                    format!("host capability `{capability}` is not registered"),
                )
                .with_code("host_capability_unavailable")
            })?;
        provider.invoke(action, payload).await
    }
}
