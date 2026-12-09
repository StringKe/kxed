use crate::cache::{Cache, CacheCapability};
use crate::auth::otp::{CacheOtpStore, OtpConfig, OtpService, OtpStore};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use std::sync::Arc;

enum StoreSource {
    Cache,
    Custom(Option<Arc<dyn OtpStore>>),
}

/// 声明通用 OTP 验证码服务已就绪的能力标记。
#[derive(Clone, Copy, Debug, Default)]
pub struct OtpCapability;

impl PluginCapability for OtpCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("OtpPlugin::new()", "otp"),
    );
}

/// 注册 [`OtpService`] 的独立插件；默认基于 [`CachePlugin`](crate::cache::CachePlugin) 存储并支持自定义 [`OtpStore`] 注入。
pub struct OtpPlugin {
    source: StoreSource,
}

impl Default for OtpPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl OtpPlugin {
    /// 创建默认基于 [`CachePlugin`](crate::cache::CachePlugin) 的 [`OtpPlugin`] 实例。
    pub fn new() -> Self {
        Self {
            source: StoreSource::Cache,
        }
    }

    /// 注入自定义 [`OtpStore`] 后端（如业务审计数据库表），注入后不再强依赖 [`CacheCapability`]。
    pub fn with_store(mut self, store: impl OtpStore) -> Self {
        self.source = StoreSource::Custom(Some(Arc::new(store)));
        self
    }
}

impl Plugin for OtpPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        if matches!(self.source, StoreSource::Cache) {
            dependencies.require_capability::<CacheCapability>();
        }
        dependencies.provide_capability::<OtpCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let mut config = (*ctx.config::<OtpConfig>()?).clone();
        if !ctx.process_local_probe()?.configured("otp.key_prefix")? {
            let app = ctx.config::<kxed_core::crypto::AppConfig>()?;
            if app.effective_slug().is_some() {
                config.key_prefix = app.redis_prefix("otp");
            }
        }
        let store: Arc<dyn OtpStore> = match &mut self.source {
            StoreSource::Cache => {
                let cache = ctx.require_state::<Cache>()?;
                Arc::new(CacheOtpStore::new(cache, config.key_prefix.clone()))
            }
            StoreSource::Custom(slot) => slot
                .take()
                .ok_or_else(|| PluginError::message("custom otp store was already consumed"))?,
        };
        let _service = ctx.provide(OtpService::new(store, config))?;
        Ok(())
    }
}
