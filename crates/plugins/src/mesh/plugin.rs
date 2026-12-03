use crate::mesh::client::MeshRuntime;
use crate::mesh::config::{MeshConfig, MeshPeerConfig};
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::{run_session, SessionContext};
use crate::mesh::stream::MeshStream;
use crate::mesh::transport::{dial_outbound, split_inbound};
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

const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);
const DRAIN_FRACTION: f32 = 0.5;
const DRAIN_FLOOR: Duration = Duration::from_millis(200);

/// 声明内网双向对等互联能力已注册的能力标记。
pub struct MeshCapability;

impl PluginCapability for MeshCapability {}

/// 多 kxed 实例内网双向对等互联插件，支持同步 RPC、异步通知、双向实时流与反向调用。
pub struct MeshPlugin {
    config_override: Option<MeshConfig>,
    handlers: MeshHandlers,
    registry: Arc<MeshRegistry>,
    stop: CancellationToken,
    resolved_config: Option<Arc<MeshConfig>>,
    local_slug: Option<String>,
    local_instance_id: Option<String>,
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
    }

    fn embedded_plugins() -> Vec<PluginId> {
        vec![PluginId::of::<MeshCapability>()]
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let _ = self.load_config(probe.config::<MeshConfig>())?;
        Ok(())
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let config = Arc::new(self.load_config(ctx.config::<MeshConfig>())?);
        if !config.enabled {
            return Ok(());
        }
        let local_slug = Self::resolve_slug(ctx.config::<AppConfig>());
        let local_instance_id = config
            .instance_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        let runtime = MeshRuntime {
            local_slug: local_slug.clone(),
            local_instance_id: local_instance_id.clone(),
            default_call_timeout: config.default_call_timeout,
            registry: Arc::clone(&self.registry),
        };
        ctx.provide(runtime)?;

        let handlers = Arc::new(self.handlers.clone());
        let registry = Arc::clone(&self.registry);
        let stop = self.stop.clone();
        let ws_config = Arc::clone(&config);
        let ws_slug = local_slug.clone();
        let ws_instance = local_instance_id.clone();

        let routes = ctx.require_state::<WsRoutes>()?;
        routes.ws_with_protocols_and_get(
            &config.path,
            &[MESH_SUBPROTOCOL],
            move |socket| {
                let app_ctx = socket.ctx().clone();
                let (reader, writer) = split_inbound(socket);
                let session_ctx = SessionContext {
                    local_slug: ws_slug.clone(),
                    local_instance_id: ws_instance.clone(),
                    config: Arc::clone(&ws_config),
                    handlers: Arc::clone(&handlers),
                    registry: Arc::clone(&registry),
                    app_ctx,
                    stop: stop.clone(),
                };
                async move {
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
        let Some(config) = self.resolved_config.clone() else {
            return Ok(());
        };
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
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let handlers = Arc::new(self.handlers.clone());
        let app_ctx = AppCtx::new(ctx.app_state());

        for (peer_name, peer_cfg) in &config.peers {
            if peer_cfg.urls.is_empty() {
                continue;
            }
            let dial_cfg = Arc::clone(&config);
            let dial_peer = peer_cfg.clone();
            let dial_handlers = Arc::clone(&handlers);
            let dial_registry = Arc::clone(&self.registry);
            let dial_stop = self.stop.clone();
            let dial_slug = local_slug.clone();
            let dial_instance = local_instance_id.clone();
            let dial_ctx = app_ctx.clone();
            let task_name = format!("mesh-dialer-{peer_name}");
            let peer_label = peer_name.clone();
            ctx.spawn(&task_name, async move {
                drive_dialer(
                    peer_label,
                    dial_peer,
                    dial_slug,
                    dial_instance,
                    dial_cfg,
                    dial_handlers,
                    dial_registry,
                    dial_ctx,
                    dial_stop,
                )
                .await;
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

#[allow(clippy::too_many_arguments)]
async fn drive_dialer(
    peer_name: String,
    peer_cfg: MeshPeerConfig,
    local_slug: String,
    local_instance_id: String,
    config: Arc<MeshConfig>,
    handlers: Arc<MeshHandlers>,
    registry: Arc<MeshRegistry>,
    app_ctx: AppCtx,
    stop: CancellationToken,
) {
    let base_backoff = config.reconnect_backoff;
    let mut backoff = base_backoff;
    let mut url_index = 0usize;

    while !stop.is_cancelled() {
        let url = &peer_cfg.urls[url_index % peer_cfg.urls.len()];
        url_index = url_index.wrapping_add(1);

        match dial_outbound(url).await {
            Ok((reader, writer)) => {
                backoff = base_backoff;
                let session_ctx = SessionContext {
                    local_slug: local_slug.clone(),
                    local_instance_id: local_instance_id.clone(),
                    config: Arc::clone(&config),
                    handlers: Arc::clone(&handlers),
                    registry: Arc::clone(&registry),
                    app_ctx: app_ctx.clone(),
                    stop: stop.clone(),
                };
                if let Err(err) =
                    run_session(reader, writer, MeshDirection::Outbound, session_ctx).await
                {
                    tracing::debug!(peer = %peer_name, url = %url, error = %err, "outbound mesh session ended");
                }
            }
            Err(err) => {
                tracing::debug!(peer = %peer_name, url = %url, error = %err, "mesh dial failed");
            }
        }

        if stop.is_cancelled() {
            return;
        }
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(backoff) => {}
        }
        backoff = backoff.saturating_mul(2).min(MAX_RECONNECT_BACKOFF);
    }
}
