pub use kxed_livewire::actions;
pub use kxed_livewire::elements;
pub use kxed_livewire::fields;
pub use kxed_livewire::layouts;
pub use kxed_livewire::schema;
pub use kxed_livewire::{html, script, style};
pub use kxed_livewire::{
    Action, AddressError, AssetDescriptor, AssetDescriptorSource, AssetSource, Assets, Builder,
    BuilderBlock, BuilderType, Button, Checkbox, CheckboxList, CheckboxOption, ClientKind, Closure,
    ClosureCtx, Color, ColorPicker, CommandError, ComponentCall, ComponentEvent, ComponentFuture,
    ComponentOperation, ComponentUpdate, DatePicker, DateTimePicker, Dispatch, Document,
    DocumentError, Effect, EventContext, Fieldset, FileUpload, Grid, Group, HeadTag, Hidden, Html,
    IntoClosure, KeyValue, KeyValueEntry, Layout, Link, LiveBinding, LiveComponent, LivewireLimits,
    LocalAddressing, Modal, MountContext, MountError, MountedPage, Notification,
    NotificationRenderer, NumberInput, PageAddressing, Placeholder, QueryContext, Radio,
    RadioOption, RenderContext, Repeater, RepeaterItem, RuntimeError, Schema, Script, ScriptOrder,
    Section, Select, SelectOption, ServerMessage, Size, Slider, Slot, Step, Style, Tab, Tabs,
    TagsInput, TextInput, Textarea, TimePicker, Toggle, ToggleButtonOption, ToggleButtons,
    TopicAuthorizer, UploadCredentials, UploadHandler, UploadRequest, UploadedFile, Variant,
    Viewer, Wizard, ALPINE_VERSION, ASSET_VERSION, FIELD_ADD, FIELD_LOAD_MORE, FIELD_NEXT,
    FIELD_PREV, FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT, PROTOCOL_VERSION, STYLE_CSS,
};

use crate::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDependencies, PluginDrain, PluginFuture, PluginShutdown,
    PluginStart,
};
use crate::runtime::LivewireSection;
use crate::{FabricHandle, Identity, NodeCapabilities, PluginRoutes};
use axum::extract::Json;
use axum::response::IntoResponse;
use kxed_livewire::LivewireRuntime;
use std::sync::Arc;

mod assets;
mod errors;
pub(crate) mod fanout;
mod forward;
mod hardening;
mod http;
pub(crate) mod notify;
mod placement;
mod session_cookie;
mod socket;

pub(crate) use forward::{LivewireForward, LivewireInbound};
pub use notify::LivewireFanout;

use errors::{mount_error_response, reject_app_error, runtime_app_error, runtime_error_response};

const DEFAULT_ENDPOINT: &str = "/_livewire";

pub struct LivewirePlugin {
    endpoint: String,
    runtime: LivewireRuntime,
    layout: Layout,
}

impl LivewirePlugin {
    pub fn new() -> Self {
        Self {
            endpoint: DEFAULT_ENDPOINT.to_string(),
            runtime: LivewireRuntime::default(),
            layout: Layout::new(),
        }
    }

    pub fn with_config(config: LivewireLimits) -> Result<Self, String> {
        Ok(Self {
            endpoint: DEFAULT_ENDPOINT.to_string(),
            runtime: LivewireRuntime::try_new(config)?,
            layout: Layout::new(),
        })
    }

    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self.layout = self.layout.endpoint(self.endpoint.clone());
        self
    }

    pub fn layout(mut self, layout: Layout) -> Self {
        self.layout = layout.endpoint(self.endpoint.clone());
        self
    }

    pub fn notification_renderer(self, renderer: NotificationRenderer) -> Self {
        self.runtime.notification_renderer(renderer);
        self
    }

    pub fn topic_authorizer(self, authorizer: TopicAuthorizer) -> Self {
        self.runtime.topic_authorizer(authorizer);
        self
    }

    pub fn upload_handler(self, handler: UploadHandler) -> Self {
        self.runtime.upload_handler(handler);
        self
    }

    pub fn page<C, F>(self, path: impl Into<String>, factory: F) -> Result<Self, MountError>
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.runtime.page(path, factory)?;
        Ok(self)
    }

    pub fn runtime(&self) -> LivewireRuntime {
        self.runtime.clone()
    }
}

impl Default for LivewirePlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for LivewirePlugin {
    /// 官方 HTTP 加固策略先于 Livewire 生效：CSP 与 body limit 的交叉校验必须
    /// 读到已解析的策略，顺序反了就只能读到默认值。
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        #[cfg(feature = "security")]
        dependencies.after::<kxed_plugin_security::SecurityPlugin>();
        let _ = dependencies;
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> crate::plugin::PluginResult {
        validate_endpoint(&self.endpoint)?;
        self.runtime.config().validate()?;
        socket::validate_limits(self.runtime.config())?;
        let section = ctx.config::<LivewireSection>()?;
        let fabric = ctx.state::<FabricHandle>()?.as_ref().clone();
        let clustered = fabric.is_clustered();
        let forward = section.forward().enabled.resolve(clustered);
        if forward
            && !fabric
                .capabilities()
                .contains(NodeCapabilities::PUBLIC_CONNECTIONS)
        {
            // Pinned 放置下任何节点都可能成为 owner：缺 PUBLIC_CONNECTIONS 的
            // 进程铸造的 token 对全集群永远 Gone，形成静默分区，必须 fail-closed。
            return Err(
                "Livewire forward requires PUBLIC_CONNECTIONS: enable server.public.enabled or disable livewire.forward"
                    .into(),
            );
        }
        validate_cross_limits(&section, &self.runtime.config(), clustered)?;
        let runtime = ctx.provide(self.runtime.clone())?;
        // WS 路由只能在 build 期挂上，而转发器到 start 期才存在：槽位在此
        // 占位，start 期填充。N=1 / forward 关闭时槽位恒空，走纯本地路径。
        let forward_slot = ctx.provide(socket::ForwardSlot::new())?;
        let slot = forward_slot.clone();
        let routes = ctx.state::<PluginRoutes>()?;
        routes.ws_with_get(
            &self.endpoint,
            move |socket, connection| {
                socket::websocket(socket, connection, runtime.clone(), slot.clone())
            },
            |_request| async {
                Json(serde_json::json!({
                    "protocol": PROTOCOL_VERSION,
                    "transport": ["get", "query", "post", "websocket"],
                }))
                .into_response()
            },
        )
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = ctx.state::<LivewireRuntime>()?;
            hardening::validate_http_hardening(
                &ctx.app_state(),
                ctx.config_repository()?.as_ref(),
                &self.endpoint,
                &runtime.config(),
            )?;
            let fabric = ctx.state::<FabricHandle>()?.as_ref().clone();
            let section = ctx.config::<LivewireSection>()?;
            let clustered = fabric.is_clustered();
            let recovery = section.recovery().mode.resolve(clustered);
            let forward_on = section.forward().enabled.resolve(clustered);
            runtime.recovery(recovery);
            let forward_section = section.forward();
            // 两个限额只有这里拿得到：不注入 engine 就永远停在构造期默认值上，
            // 配置项与它的范围校验都会变成空承诺。
            runtime.host_limits(
                section.recovery().max_store_bytes,
                forward_section.max_pending_uploads,
            );
            let forward = if forward_on {
                let forwarder = LivewireForward::new(
                    fabric.clone(),
                    runtime.clone(),
                    self.layout.clone(),
                    forward_section.gone_grace,
                    forward_section.timeout,
                    forward_section.stream_window,
                    forward_section.stream_budget_bytes,
                    forward_section.max_inflight,
                    forward_section.source_rps,
                    recovery,
                    forward_section.max_channels,
                    forward_section.max_attachments,
                    forward_section.connection_ttl,
                    forward_section.trusted_proxy.trusts_forwarded(),
                );
                runtime.addressing(forwarder.addressing());
                runtime.prewarm_assets();
                runtime.cluster_relay(fanout::relay_closure(
                    fabric.clone(),
                    forwarder.stage(),
                    forwarder.metrics(),
                    forwarder.epoch(),
                ));
                let inbound = forwarder.inbound();
                let forwarder: Arc<LivewireForward> = ctx.provide(forwarder)?;
                ctx.state::<socket::ForwardSlot>()?.set(forwarder.clone());
                ctx.provide(inbound)?;
                ctx.provide(notify::LivewireFanout::new(
                    runtime.clone(),
                    Some(forwarder.clone()),
                ))?;
                let attachments = forwarder.attachments();
                ctx.provide(attachments.clone())?;
                spawn_attach_reaper(&ctx, attachments, forward_section.connection_ttl)?;
                Some(forwarder)
            } else {
                ctx.provide(notify::LivewireFanout::new(runtime.clone(), None))?;
                None
            };
            let endpoint = self.endpoint.clone();
            let layout = self.layout.clone();
            let sweep_runtime = runtime.clone();
            let sweep_interval = runtime.sweep_interval();
            let stop = ctx.stop_token();
            ctx.spawn("livewire-page-sweep", async move {
                loop {
                    tokio::select! {
                        _ = stop.cancelled() => return Ok(()),
                        _ = tokio::time::sleep(sweep_interval) => {}
                    }
                    sweep_runtime.sweep_expired().await;
                }
            })?;
            ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
                graphs.merge_main(http::router(&endpoint, runtime, layout, forward, recovery))
            })
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        self.runtime.begin_drain();
        // drain 中的进程不再为远端连接保活 page：全部 attachment 立即回收，
        // 各节点的浏览器会重连到存活节点并按 recovery 合同原地重挂。
        if let Ok(attachments) = ctx.state::<forward::LivewireAttachments>() {
            attachments.reap_all();
        }
        Box::pin(async { Ok(()) })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.runtime
                .shutdown()
                .await
                .map_err(|error| error.to_string().into())
        })
    }
}

/// attachment 回收器：peer 离开 live 集合与 keepalive 停止（ttl 过期）
/// 的清理都由这个周期任务执行，间隔取 connection_ttl 的三分之一。
fn spawn_attach_reaper(
    ctx: &PluginStart,
    attachments: Arc<forward::LivewireAttachments>,
    connection_ttl: std::time::Duration,
) -> crate::plugin::PluginResult {
    let interval = (connection_ttl / 3).max(std::time::Duration::from_secs(1));
    let stop = ctx.stop_token();
    ctx.spawn("livewire-attach-reaper", async move {
        loop {
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                _ = tokio::time::sleep(interval) => {}
            }
            attachments.reap();
        }
    })
}

fn validate_cross_limits(
    section: &LivewireSection,
    limits: &kxed_livewire::LivewireLimits,
    clustered: bool,
) -> crate::plugin::PluginResult {
    let forward = section.forward();
    let recovery = section.recovery();
    if forward.enabled.resolve(clustered) {
        if forward.stream_budget_bytes < limits.max_response_bytes {
            return Err(
                "livewire.forward.stream_budget_bytes must be >= the engine max_response_bytes"
                    .into(),
            );
        }
        if forward.max_channels > limits.max_pages {
            return Err("livewire.forward.max_channels must be <= the engine max_pages".into());
        }
        if forward.max_attachments > limits.max_pages {
            return Err("livewire.forward.max_attachments must be <= the engine max_pages".into());
        }
    }
    if recovery.mode.resolve(clustered) && recovery.max_store_bytes > limits.max_html_bytes {
        return Err(
            "livewire.recovery.max_store_bytes must be <= the engine max_html_bytes".into(),
        );
    }
    Ok(())
}

fn validate_endpoint(endpoint: &str) -> crate::plugin::PluginResult {
    if endpoint.starts_with('/') && endpoint.len() > 1 && !endpoint.contains('?') {
        Ok(())
    } else {
        Err("Livewire endpoint must be an absolute path without a query".into())
    }
}

pub(super) fn viewer(identity: Option<&Identity>) -> Viewer {
    match identity {
        Some(identity) => {
            let viewer = Viewer::authenticated(identity.subject());
            match identity.tenant() {
                Some(tenant) => viewer.with_tenant(tenant),
                None => viewer,
            }
        }
        None => Viewer::anonymous(),
    }
}
