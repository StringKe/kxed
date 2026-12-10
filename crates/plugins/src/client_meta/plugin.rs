use crate::client_meta::ClientMetaConfig;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};

#[cfg(all(feature = "client-meta-ip", feature = "client-meta-update"))]
const IP_DOWNLOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// 依赖请求画像（IP 地理 / 设备识别）能力的插件用 `require_capability::<ClientMetaCapability>()` 排在本插件之后。
pub struct ClientMetaCapability;

impl PluginCapability for ClientMetaCapability {}

/// 统一请求画像插件：按编译启用的子特性（`client-meta-ip`、`client-meta-device`）加载 MMDB 与设备识别规则，
/// 并在启用 `client-meta-update` 且配置了更新 URL 时通过共享热更新器原子替换内存快照。
#[derive(Default)]
pub struct ClientMetaPlugin {
    _private: (),
}

impl ClientMetaPlugin {
    /// 创建 [`ClientMetaPlugin`] 实例。
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for ClientMetaPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<ClientMetaCapability>();
        #[cfg(feature = "client-meta-update")]
        declaration.after::<crate::http_client::HttpClientPlugin>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<ClientMetaConfig>()?;

        #[cfg(feature = "client-meta-ip")]
        if config.ip.is_enabled() {
            if !config.ip.database.is_file() {
                return Err(PluginError::config(format!(
                    "client_meta.ip.database {} is not an existing file",
                    config.ip.database.display()
                )));
            }
            if config.ip.update.url().is_some() {
                check_update_prereq(probe, "client_meta.ip.update.url")?;
            }
        }

        #[cfg(feature = "client-meta-device")]
        {
            if let Some(path) = &config.device.rules_path {
                if !path.is_file() {
                    return Err(PluginError::config(format!(
                        "client_meta.device.rules_path {} is not an existing file",
                        path.display()
                    )));
                }
            }
            if config.device.update.url().is_some() {
                check_update_prereq(probe, "client_meta.device.update.url")?;
            }
        }

        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<ClientMetaConfig>()?;

        #[cfg(feature = "client-meta-ip")]
        if config.ip.is_enabled() {
            start_ip(&ctx, &config.ip).await?;
        }

        #[cfg(feature = "client-meta-device")]
        start_device(&ctx, &config.device).await?;

        Ok(())
    }
}

fn check_update_prereq(_probe: &ProcessLocalProbe, field: &str) -> PluginResult {
    #[cfg(feature = "client-meta-update")]
    {
        if !_probe.is_registered::<crate::http_client::HttpClientPlugin>() {
            return Err(PluginError::config(format!(
                "{field} needs HttpClientPlugin to be registered"
            )));
        }
        Ok(())
    }
    #[cfg(not(feature = "client-meta-update"))]
    Err(PluginError::config(format!(
        "{field} needs the kxed feature `client-meta-update` (kxed-plugins feature `client-meta-update`)"
    )))
}

#[cfg(feature = "client-meta-ip")]
async fn start_ip(ctx: &PluginRun, config: &crate::client_meta::IpConfig) -> PluginResult {
    use crate::client_meta::ip::database::{self, IpDatabase};

    let path = config.database.clone();
    let reader = tokio::task::spawn_blocking(move || database::open(&path))
        .await
        .map_err(|error| {
            PluginError::message(format!(
                "client_meta.ip: the database load task failed: {error}"
            ))
        })?
        .map_err(PluginError::config)?;
    let _database = ctx.provide(IpDatabase::new(reader))?;

    #[cfg(feature = "client-meta-update")]
    if let Some(url) = config.update.url() {
        if kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        let client = ctx.require_state::<crate::http_client::HttpClient>()?;
        let spec = crate::client_meta::updater::RemoteUpdateSpec {
            client,
            url: url.to_owned(),
            timeout: IP_DOWNLOAD_TIMEOUT,
            interval: config.update.interval,
            use_etag: false,
            max_bytes: None,
            expected_sha256: None,
            persist_path: Some(config.database.clone()),
        };
        let database = _database;
        let stop = ctx.stop_token();
        ctx.spawn(
            "client-meta-ip-update",
            crate::client_meta::updater::run_remote_updater(
                spec,
                stop,
                |bytes| {
                    database::parse(bytes)
                        .and_then(|reader| reader.verify().map(|()| reader))
                        .map_err(|error| {
                            format!("the download is not a valid MaxMind DB file: {error}")
                        })
                },
                move |reader| {
                    let build_epoch = reader.metadata().build_epoch;
                    database.replace(reader);
                    build_epoch
                },
                |outcome| match outcome {
                    crate::client_meta::updater::RemoteRefreshOutcome::Reloaded(build_epoch) => {
                        tracing::info!(build_epoch, "the IP database was updated");
                    }
                    crate::client_meta::updater::RemoteRefreshOutcome::NotModified => {}
                    crate::client_meta::updater::RemoteRefreshOutcome::Failed(error) => {
                        tracing::warn!(
                            %error,
                            "the IP database update failed; keeping the current one"
                        );
                    }
                },
            ),
        )?;
    }

    Ok(())
}

#[cfg(feature = "client-meta-device")]
async fn start_device(ctx: &PluginRun, config: &crate::client_meta::DeviceConfig) -> PluginResult {
    use crate::client_meta::device::rules::CompiledRuleSet;
    use crate::client_meta::device::DeviceDetector;

    let rules_path = config.rules_path.clone();
    let max_rules_bytes = config.update.max_rules_bytes;
    let builtin_fallback = config.builtin_fallback;
    let compiled = tokio::task::spawn_blocking(move || match rules_path {
        Some(path) => CompiledRuleSet::open_file(&path, max_rules_bytes, builtin_fallback),
        None => Ok(CompiledRuleSet::builtin()),
    })
    .await
    .map_err(|error| {
        PluginError::message(format!(
            "client_meta.device: the rules load task failed: {error}"
        ))
    })?
    .map_err(|error| PluginError::config(error.to_string()))?;
    let _detector = ctx.provide(DeviceDetector::from_compiled(compiled, config))?;

    #[cfg(feature = "client-meta-update")]
    if let Some(url) = config.update.url() {
        if kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        let client = ctx.require_state::<crate::http_client::HttpClient>()?;
        let spec = crate::client_meta::updater::RemoteUpdateSpec {
            client,
            url: url.to_owned(),
            timeout: config.update.timeout,
            interval: config.update.interval,
            use_etag: true,
            max_bytes: Some(config.update.max_rules_bytes),
            expected_sha256: config.update.sha256(),
            persist_path: config.rules_path.clone(),
        };
        let detector = _detector;
        let stop = ctx.stop_token();
        ctx.spawn(
            "client-meta-device-update",
            crate::client_meta::updater::run_remote_updater(
                spec,
                stop,
                move |bytes| {
                    CompiledRuleSet::from_json_bytes(&bytes, max_rules_bytes, builtin_fallback)
                        .map_err(|error| error.to_string())
                },
                move |compiled| detector.replace_rules(compiled),
                |outcome| match outcome {
                    crate::client_meta::updater::RemoteRefreshOutcome::Reloaded(summary) => {
                        crate::client_meta::device::metrics::record_rules_reload("reloaded");
                        tracing::info!(
                            version = summary.version.as_deref().unwrap_or("unnamed"),
                            rules = summary.rule_count,
                            "device detection rules were reloaded"
                        );
                    }
                    crate::client_meta::updater::RemoteRefreshOutcome::NotModified => {
                        crate::client_meta::device::metrics::record_rules_reload("not_modified");
                        tracing::debug!("device detection rules not modified (304)");
                    }
                    crate::client_meta::updater::RemoteRefreshOutcome::Failed(error) => {
                        use crate::client_meta::updater::RemoteUpdateError;
                        let metric_outcome = match &error {
                            RemoteUpdateError::TooLarge { .. }
                            | RemoteUpdateError::DigestMismatch
                            | RemoteUpdateError::Parse(_) => "invalid",
                            RemoteUpdateError::Network(_) | RemoteUpdateError::Persist(_) => {
                                "failed"
                            }
                        };
                        crate::client_meta::device::metrics::record_rules_reload(metric_outcome);
                        tracing::warn!(
                            error = %error,
                            "device detection rules update failed; keeping current rules"
                        );
                    }
                },
            ),
        )?;
    }

    Ok(())
}
