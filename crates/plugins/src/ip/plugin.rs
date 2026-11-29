use crate::ip::database::{self, IpDatabase};
use crate::ip::IpConfig;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};

/// 启动时加载 `ip.database` 并提供 [`IpDatabase`]；配置 `ip.update.url` 时启动受管任务 `ip-update` 定期下载校验并原子热替换。
#[derive(Default)]
pub struct IpPlugin {
    _private: (),
}

impl IpPlugin {
    /// 创建 [`IpPlugin`] 实例。
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for IpPlugin {
    fn declare(&self, _declaration: &mut PluginDeclaration) {
        #[cfg(feature = "ip-update")]
        _declaration.after::<crate::http_client::HttpClientPlugin>();
    }

    /// 文件存在与更新依赖只看配置与注册清单，预检与 start 因此同结论；文件内容在 start 里解析。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<IpConfig>()?;
        if !config.database.is_file() {
            return Err(PluginError::config(format!(
                "ip.database {} is not an existing file",
                config.database.display()
            )));
        }
        if config.update.url().is_none() {
            return Ok(());
        }
        #[cfg(feature = "ip-update")]
        if !probe.is_registered::<crate::http_client::HttpClientPlugin>() {
            return Err(PluginError::config(
                "ip.update.url needs HttpClientPlugin to be registered",
            ));
        }
        #[cfg(not(feature = "ip-update"))]
        return Err(PluginError::config(
            "ip.update.url needs the kxed feature `ip-update` (kxed-plugins feature `ip-update`)",
        ));
        #[cfg(feature = "ip-update")]
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<IpConfig>()?;
        let path = config.database.clone();
        let reader = tokio::task::spawn_blocking(move || database::open(&path))
            .await
            .map_err(|error| {
                PluginError::message(format!("ip: the database load task failed: {error}"))
            })?
            .map_err(PluginError::config)?;
        let _database = ctx.provide(IpDatabase::new(reader))?;
        #[cfg(feature = "ip-update")]
        if let Some(url) = config.update.url() {
            if kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
                return Ok(());
            }
            let client = ctx.require_state::<crate::http_client::HttpClient>()?;
            let updating = crate::ip::update::Update {
                database: _database,
                client,
                url: url.to_owned(),
                path: config.database.clone(),
            };
            return ctx.spawn(
                "ip-update",
                updating.run(config.update.interval, ctx.stop_token()),
            );
        }
        Ok(())
    }
}
