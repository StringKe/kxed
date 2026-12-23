use crate::mesh::client::MeshRuntime;
use crate::mesh::config::MeshConfig;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use crate::mesh::handlers::test_mesh_loopback_pair;
pub(crate) use crate::mesh::handlers::MeshHandlerRegistrar;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::listener::{bind_and_spawn_listener, MeshListenerHandle};
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::spawn_peer_dialers;
use crate::mesh::stream::MeshStream;
use crate::mesh::transport::build_tls_server_config;
use crate::mesh::types::MeshCaller;
use kxed_core::command::RouteInfo;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginId, PluginResult,
    PluginRun, PluginStop, ProcessLocalProbe,
};
use kxed_core::{AppCtx, AppErr, ConfigRepository, ProcessRole};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const DRAIN_FRACTION: f32 = 0.5;
const DRAIN_FLOOR: Duration = Duration::from_millis(200);
const LISTENER_DRAIN_GRACE_CAP: Duration = Duration::from_secs(2);
const LISTENER_SHUTDOWN_GRACE: Duration = Duration::from_millis(200);

/// 声明内网双向对等互联能力已注册的能力标记。
pub struct MeshCapability;

impl PluginCapability for MeshCapability {}

/// `start` 阶段发布的独立 Mesh 监听器实际绑定地址，供宿主接入 `TransportState`、`Running::mesh_addr`、`AddrFile` 与启动日志。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshBoundAddr(pub SocketAddr);

/// `MeshPlugin::with_config(...)` 显式覆写配置时发布的启用标记，供 `check_config` 阶段同源判定 Mesh 是否启用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MeshEnabledOverride(pub(crate) bool);

/// 多 kxed 实例内网双向对等互联插件，支持独立私网监听、同步 RPC、异步通知、双向实时流与反向调用。
pub struct MeshPlugin {
    config_override: Option<MeshConfig>,
    pub(crate) handlers: MeshHandlers,
    registry: Arc<MeshRegistry>,
    accept_stop: CancellationToken,
    session_stop: CancellationToken,
    bound_addr: Arc<OnceLock<SocketAddr>>,
    listener_handle: Option<MeshListenerHandle>,
    next_dial_slot: Arc<AtomicU32>,
    resolved_config: Option<Arc<MeshConfig>>,
    local_slug: Option<String>,
    local_instance_id: Option<String>,
    local_boot_id: [u8; 16],
}

impl Default for MeshPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl MeshPlugin {
    /// 构造默认的 Mesh 插件实例（读取 `[mesh]` 配置节）。
    pub fn new() -> Self {
        Self {
            config_override: None,
            handlers: MeshHandlers::default(),
            registry: Arc::new(MeshRegistry::new()),
            accept_stop: CancellationToken::new(),
            session_stop: CancellationToken::new(),
            bound_addr: Arc::new(OnceLock::new()),
            listener_handle: None,
            next_dial_slot: Arc::new(AtomicU32::new(1)),
            resolved_config: None,
            local_slug: None,
            local_instance_id: None,
            local_boot_id: *uuid::Uuid::new_v4().as_bytes(),
        }
    }

    /// 显式提供 `MeshConfig`（优先于配置仓库中的 `[mesh]` 段）。
    #[must_use]
    pub fn with_config(mut self, config: MeshConfig) -> Self {
        self.config_override = Some(config);
        self
    }

    /// 注册同步 RPC 处理器。
    #[must_use]
    pub fn with_call_handler<Req, Resp, F, Fut>(self, method: impl Into<String>, handler: F) -> Self
    where
        Req: DeserializeOwned + Send + 'static,
        Resp: Serialize + Send + 'static,
        F: Fn(MeshCaller, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Resp, AppErr>> + Send + 'static,
    {
        self.handlers.insert_call(method, handler);
        self
    }

    /// 注册异步通知处理器。
    #[must_use]
    pub fn with_notify_handler<Evt, F, Fut>(self, topic: impl Into<String>, handler: F) -> Self
    where
        Evt: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Evt) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.handlers.insert_notify(topic, handler);
        self
    }

    /// 注册双向实时流处理器。
    #[must_use]
    pub fn with_stream_handler<Req, F, Fut>(self, method: impl Into<String>, handler: F) -> Self
    where
        Req: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Req, MeshStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.handlers.insert_stream(method, handler);
        self
    }

    fn load_config(
        &self,
        config_result: PluginResult<Arc<MeshConfig>>,
    ) -> PluginResult<MeshConfig> {
        let cfg = match &self.config_override {
            Some(override_cfg) => override_cfg.clone(),
            None => (*config_result?).clone(),
        };
        kxed_core::ConfigSection::validate(&cfg)
            .map_err(|err| PluginError::config(err.to_string()))?;
        Ok(cfg)
    }

    fn resolve_slug(app_cfg: PluginResult<Arc<AppConfig>>) -> String {
        app_cfg
            .ok()
            .and_then(|cfg| cfg.effective_slug())
            .unwrap_or_else(|| "kxed".to_owned())
    }
}

impl Plugin for MeshPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<MeshCapability>();
        if let Some(cfg) = &self.config_override {
            declaration.publish(MeshEnabledOverride(cfg.enabled));
        }
    }

    fn embedded_plugins() -> Vec<PluginId> {
        vec![PluginId::of::<MeshCapability>()]
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let cfg = self.load_config(probe.config::<MeshConfig>())?;
        if cfg.enabled && cfg.tls.enabled {
            build_tls_server_config(&cfg.tls)
                .map_err(|err| PluginError::config(err.to_string()))?;
        }
        Ok(())
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::mesh::trace::MeshTraceContributor))?;
        let config = Arc::new(self.load_config(ctx.config::<MeshConfig>())?);
        if !config.enabled {
            return Ok(());
        }
        let local_slug = Self::resolve_slug(ctx.config::<AppConfig>());
        let local_instance_id = config
            .instance_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        let runtime = MeshRuntime {
            local_slug: local_slug.clone(),
            local_instance_id: local_instance_id.clone(),
            default_call_timeout: config.default_call_timeout,
            bound_addr: Arc::clone(&self.bound_addr),
            registry: Arc::clone(&self.registry),
        };
        ctx.provide(runtime)?;
        ctx.provide(MeshHandlerRegistrar::new(self.handlers.clone()))?;

        self.resolved_config = Some(config);
        self.local_slug = Some(local_slug);
        self.local_instance_id = Some(local_instance_id);
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let Some(config) = self.resolved_config.clone() else {
            return Ok(());
        };
        let bridge_stop = ctx.stop_token();
        let accept_stop = self.accept_stop.clone();
        let session_stop = self.session_stop.clone();
        ctx.spawn("mesh-stop-bridge", async move {
            bridge_stop.cancelled().await;
            accept_stop.cancel();
            session_stop.cancel();
            Ok(())
        })?;

        let local_slug = self.local_slug.as_deref().unwrap_or("kxed");
        let local_instance_id = self
            .local_instance_id
            .as_deref()
            .ok_or_else(|| PluginError::message("mesh plugin was not built"))?;
        let handlers = Arc::new(self.handlers.clone());
        let app_ctx = AppCtx::new(ctx.app_state());

        let configured_bind = config
            .parsed_bind()
            .map_err(|err| PluginError::config(err.to_string()))?;
        let role = ctx.process_role();
        let effective_bind = config
            .effective_bind_for_role(role)
            .map_err(|err| PluginError::config(err.to_string()))?;
        if let Some(bind_addr) = effective_bind {
            if !bind_addr.ip().to_canonical().is_loopback()
                && config.allow_ips.is_empty()
                && !config.tls.enabled
            {
                tracing::warn!(
                    target: "kxed::mesh",
                    bind = %bind_addr,
                    "mesh.bind is reachable beyond loopback without mesh.allow_ips or mesh.tls; set mesh.allow_ips to restrict private network sources"
                );
            }
            let tls_acceptor = if config.tls.enabled {
                let server_cfg = build_tls_server_config(&config.tls)
                    .map_err(|err| PluginError::config(err.to_string()))?;
                Some(tokio_rustls::TlsAcceptor::from(server_cfg))
            } else {
                None
            };
            let handle = bind_and_spawn_listener(
                bind_addr,
                Arc::clone(&config),
                tls_acceptor,
                local_slug.to_owned(),
                local_instance_id.to_owned(),
                self.local_boot_id,
                Arc::clone(&handlers),
                Arc::clone(&self.registry),
                app_ctx.clone(),
                self.accept_stop.clone(),
                self.session_stop.clone(),
            )
            .await
            .map_err(|err| PluginError::message(err.to_string()))?;
            let _ = self.bound_addr.set(handle.bound_addr);
            ctx.provide(MeshBoundAddr(handle.bound_addr))?;
            self.listener_handle = Some(handle);
        } else if let Some(bind_addr) = configured_bind {
            tracing::info!(
                target: "kxed::mesh",
                bind = %bind_addr,
                role = %role,
                "skipping mesh.bind in worker role; outbound peer dialers remain active"
            );
        }

        self.registry.set_workers_dial(
            role == ProcessRole::Web && !config.listen_in_worker && !config.peers.is_empty(),
        );
        spawn_peer_dialers(
            &ctx,
            &config,
            local_slug,
            local_instance_id,
            self.local_boot_id,
            Arc::clone(&self.next_dial_slot),
            &handlers,
            &self.registry,
            &app_ctx,
            &self.session_stop,
        )?;
        Ok(())
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.accept_stop.cancel();
        self.registry.begin_drain();
        let budget = ctx.slice(DRAIN_FRACTION, DRAIN_FLOOR);
        self.registry.wait_in_flight_zero(budget).await;
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.accept_stop.cancel();
        self.session_stop.cancel();
        self.registry.close_all();
        if let Some(handle) = self.listener_handle.take() {
            let grace = ctx.remaining().min(LISTENER_DRAIN_GRACE_CAP);
            handle.shutdown(grace).await;
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.accept_stop.cancel();
        self.session_stop.cancel();
        self.registry.close_all();
        if let Some(handle) = self.listener_handle.take() {
            handle.shutdown(LISTENER_SHUTDOWN_GRACE).await;
        }
        Ok(())
    }

    fn routes(&self, _config: &ConfigRepository) -> Result<Vec<RouteInfo>, PluginError> {
        Ok(Vec::new())
    }
}

impl Drop for MeshPlugin {
    fn drop(&mut self) {
        self.accept_stop.cancel();
        self.session_stop.cancel();
    }
}
