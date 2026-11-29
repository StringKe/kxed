use crate::device::rules::CompiledRuleSet;
use crate::device::{DeviceConfig, DeviceDetector};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};

/// 依赖设备识别能力的插件用 `require_capability::<DeviceCapability>()` 排在本插件之后。
pub struct DeviceCapability;

impl PluginCapability for DeviceCapability {}

/// 启动时加载内置（或可选 `device.rules_path` 外部 JSON）规则并发布 [`DeviceDetector`]；
/// 配置 `device.update.url` 时启动受管任务 `device-update` 定期拉取、校验并原子热更新规则集。
#[derive(Default)]
pub struct DevicePlugin {
    _private: (),
}

impl DevicePlugin {
    /// 创建 [`DevicePlugin`] 实例。
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for DevicePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<DeviceCapability>();
        #[cfg(feature = "device-update")]
        declaration.after::<crate::http_client::HttpClientPlugin>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<DeviceConfig>()?;
        if let Some(path) = &config.rules_path {
            if !path.is_file() {
                return Err(PluginError::config(format!(
                    "device.rules_path {} is not an existing file",
                    path.display()
                )));
            }
        }
        if config.update.url().is_none() {
            return Ok(());
        }
        #[cfg(feature = "device-update")]
        if !probe.is_registered::<crate::http_client::HttpClientPlugin>() {
            return Err(PluginError::config(
                "device.update.url needs HttpClientPlugin to be registered",
            ));
        }
        #[cfg(not(feature = "device-update"))]
        return Err(PluginError::config(
            "device.update.url needs the kxed feature `device-update` (kxed-plugins feature `device-update`)",
        ));
        #[cfg(feature = "device-update")]
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<DeviceConfig>()?;
        let rules_path = config.rules_path.clone();
        let max_rules_bytes = config.update.max_rules_bytes;
        let builtin_fallback = config.builtin_fallback;
        let compiled = tokio::task::spawn_blocking(move || match rules_path {
            Some(path) => CompiledRuleSet::open_file(&path, max_rules_bytes, builtin_fallback),
            None => Ok(CompiledRuleSet::builtin()),
        })
        .await
        .map_err(|error| {
            PluginError::message(format!("device: the rules load task failed: {error}"))
        })?
        .map_err(|error| PluginError::config(error.to_string()))?;
        let _detector = ctx.provide(DeviceDetector::from_compiled(compiled, &config))?;
        #[cfg(feature = "device-update")]
        if let Some(url) = config.update.url() {
            if kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
                return Ok(());
            }
            let client = ctx.require_state::<crate::http_client::HttpClient>()?;
            let updating = crate::device::update::Update {
                detector: _detector,
                client,
                url: url.to_owned(),
                timeout: config.update.timeout,
                expected_sha256: config.update.sha256(),
                max_rules_bytes: config.update.max_rules_bytes,
                builtin_fallback: config.builtin_fallback,
                persist_path: config.rules_path.clone(),
            };
            return ctx.spawn(
                "device-update",
                updating.run(config.update.interval, ctx.stop_token()),
            );
        }
        Ok(())
    }
}
