use crate::mesh::client::MeshRuntime;
use crate::mesh::config::MeshConfig;
#[cfg(feature = "mesh-iam")]
use crate::mesh::ctx::AppCtxMesh;
use crate::mesh::guard::{mount_inbound_guard, IpAllowlist};
use crate::mesh::handlers::MeshHandlers;
#[cfg(feature = "mesh-iam")]
use crate::mesh::iam::hub_mount::IamHubMount;
#[cfg(feature = "mesh-iam")]
use crate::mesh::iam::MeshIamSpoke;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::{run_session, spawn_peer_dialers, SessionContext};
use crate::mesh::stream::MeshStream;
use crate::mesh::transport::split_inbound;
use crate::mesh::types::{MeshCaller, MeshDirection};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginId, PluginResult,
    PluginRun, PluginStop, ProcessLocalProbe,
};
use kxed_core::{AppCtx, AppErr, WsRoutes};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const DRAIN_FRACTION: f32 = 0.5;
const DRAIN_FLOOR: Duration = Duration::from_millis(200);

/// 声明内网双向对等互联能力已注册的能力标记。
pub struct MeshCapability;

impl PluginCapability for MeshCapability {}

/// `build` 阶段发布的已启用 Mesh WebSocket 端点路径，供 `SecurityPlugin` 精确豁免 CSWSH `Origin` 校验，并供 `AuthPlugin` 放行 Mesh 自身 PSK 握手。
#[cfg(any(feature = "security", feature = "auth"))]
pub(crate) struct MeshEndpointPath(pub(crate) String);

/// 多 kxed 实例内网双向对等互联插件，支持同步 RPC、异步通知、双向实时流与反向调用。
pub struct MeshPlugin {
    config_override: Option<MeshConfig>,
    pub(crate) handlers: MeshHandlers,
    registry: Arc<MeshRegistry>,
    stop: CancellationToken,
    resolved_config: Option<Arc<MeshConfig>>,
    local_slug: Option<String>,
    local_instance_id: Option<String>,
    #[cfg(feature = "mesh-iam")]
    pub(crate) iam_hub: Option<IamHubMount>,
    #[cfg(feature = "mesh-iam")]
    pub(crate) iam_spoke: Option<MeshIamSpoke>,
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
            stop: CancellationToken::new(),
            resolved_config: None,
            local_slug: None,
            local_instance_id: None,
            #[cfg(feature = "mesh-iam")]
            iam_hub: None,
            #[cfg(feature = "mesh-iam")]
            iam_spoke: None,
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
    pub fn with_call_handler<Req, Resp, F, Fut>(
        mut self,
        method: impl Into<String>,
        handler: F,
    ) -> Self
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
    pub fn with_notify_handler<Evt, F, Fut>(mut self, topic: impl Into<String>, handler: F) -> Self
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
    pub fn with_stream_handler<Req, F, Fut>(mut self, method: impl Into<String>, handler: F) -> Self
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
        #[cfg(feature = "mesh-iam")]
        if let Some(hub) = &self.iam_hub {
            hub.declare(declaration);
        }
    }

    fn embedded_plugins() -> Vec<PluginId> {
        vec![PluginId::of::<MeshCapability>()]
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let _cfg = self.load_config(probe.config::<MeshConfig>())?;
        #[cfg(feature = "mesh-iam")]
        if let Some(hub) = &self.iam_hub {
            hub.check_config(probe)?;
        }
        Ok(())
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let config = Arc::new(self.load_config(ctx.config::<MeshConfig>())?);
        if !config.enabled {
            #[cfg(feature = "mesh-iam")]
            if let Some(hub) = &self.iam_hub {
                hub.provide_on_build(ctx)?;
            }
            return Ok(());
        }
        let local_slug = Self::resolve_slug(ctx.config::<AppConfig>());
        let local_instance_id = config
            .instance_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| kxed_utils::id::next_id().to_string());

        let runtime = MeshRuntime {
            local_slug: local_slug.clone(),
            local_instance_id: local_instance_id.clone(),
            default_call_timeout: config.default_call_timeout,
            registry: Arc::clone(&self.registry),
        };
        ctx.provide(runtime)?;
        #[cfg(any(feature = "security", feature = "auth"))]
        ctx.provide(MeshEndpointPath(config.path.clone()))?;
        #[cfg(feature = "mesh-iam")]
        if let Some(hub) = &self.iam_hub {
            hub.provide_on_build(ctx)?;
        }
        #[cfg(feature = "mesh-iam")]
        if let Some(mut spoke) = self.iam_spoke.take() {
            if let Some(url) = config.iam.admin_url.as_deref().filter(|s| !s.trim().is_empty()) {
                spoke = spoke.with_admin_url(url.trim());
                spoke.install_handlers(&mut self.handlers);
            }
            ctx.provide(spoke.clone())?;
            self.iam_spoke = Some(spoke);
        }

        let handlers = Arc::new(self.handlers.clone());
        let registry = Arc::clone(&self.registry);
        let stop = self.stop.clone();
        let ws_config = Arc::clone(&config);
        let ws_slug = local_slug.clone();
        let ws_instance = local_instance_id.clone();

        let allow_ips =
            Arc::new(IpAllowlist::parse(&config.allow_ips).map_err(PluginError::config)?);
        let routes = ctx.require_state::<WsRoutes>()?;
        routes.ws_with_protocols_and_get(
            &config.path,
            &[MESH_SUBPROTOCOL],
            move |socket| {
                let client_ip = socket.client_ip();
                let allow_ips = Arc::clone(&allow_ips);
                let registry = Arc::clone(&registry);
                let ws_config = Arc::clone(&ws_config);
                let handlers = Arc::clone(&handlers);
                let ws_slug = ws_slug.clone();
                let ws_instance = ws_instance.clone();
                let stop = stop.clone();
                async move {
                    if !allow_ips.is_empty() && !client_ip.is_some_and(|ip| allow_ips.allows(ip)) {
                        let _ = socket.close();
                        return Ok(());
                    }
                    let Some(_conn_guard) = registry.try_acquire_inbound(ws_config.max_connections)
                    else {
                        let _ = socket.close();
                        return Ok(());
                    };
                    let app_ctx = socket.ctx().clone();
                    let (reader, writer) = split_inbound(socket);
                    let session_ctx = SessionContext {
                        local_slug: ws_slug,
                        local_instance_id: ws_instance,
                        expected_peer_slug: None,
                        config: ws_config,
                        handlers,
                        registry,
                        app_ctx,
                        stop,
                    };
                    if let Err(err) =
                        run_session(reader, writer, MeshDirection::Inbound, session_ctx).await
                    {
                        tracing::debug!(error = %err, "inbound mesh session ended");
                    }
                    Ok(())
                }
            },
            |_request| async {
                (
                    StatusCode::UPGRADE_REQUIRED,
                    "kxed mesh endpoint requires WebSocket upgrade",
                )
                    .into_response()
            },
        )?;

        self.resolved_config = Some(config);
        self.local_slug = Some(local_slug);
        self.local_instance_id = Some(local_instance_id);
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        #[cfg(feature = "mesh-iam")]
        if let Some(hub) = &self.iam_hub {
            hub.resolve_on_start(&ctx).await?;
        }
        let Some(config) = self.resolved_config.clone() else {
            return Ok(());
        };
        mount_inbound_guard(&ctx, &config, &self.registry)?;
        let bridge_stop = ctx.stop_token();
        let mesh_stop = self.stop.clone();
        ctx.spawn("mesh-stop-bridge", async move {
            bridge_stop.cancelled().await;
            mesh_stop.cancel();
            Ok(())
        })?;

        let local_slug = self.local_slug.clone().unwrap_or_else(|| "kxed".to_owned());
        let local_instance_id = self
            .local_instance_id
            .clone()
            .unwrap_or_else(|| kxed_utils::id::next_id().to_string());
        let handlers = Arc::new(self.handlers.clone());
        let app_ctx = AppCtx::new(ctx.app_state());
        spawn_peer_dialers(
            &ctx,
            &config,
            &local_slug,
            &local_instance_id,
            &handlers,
            &self.registry,
            &app_ctx,
            &self.stop,
        )?;
        #[cfg(feature = "mesh-iam")]
        if let Some(spoke) = self.iam_spoke.clone() {
            let mesh = app_ctx.mesh();
            let stop = self.stop.clone();
            ctx.spawn("mesh-iam-spoke-register", async move {
                spoke.run_auto_register(mesh, stop).await;
                Ok(())
            })?;
        }
        Ok(())
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.registry.begin_drain();
        let budget = ctx.slice(DRAIN_FRACTION, DRAIN_FLOOR);
        self.registry.wait_in_flight_zero(budget).await;
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        self.stop.cancel();
        self.registry.close_all();
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.stop.cancel();
        self.registry.close_all();
        Ok(())
    }
}

impl Drop for MeshPlugin {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
