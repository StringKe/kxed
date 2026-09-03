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
    HttpStage, Plugin, PluginBuild, PluginDrain, PluginFuture, PluginShutdown, PluginStart,
};
use crate::runtime::LivewireSection;
use crate::{FabricHandle, Identity, NodeCapabilities, PluginRoutes};
use axum::extract::Json;
use axum::response::IntoResponse;
use kxed_livewire::LivewireRuntime;
use std::sync::Arc;

mod assets;
mod errors;
mod forward;
mod http;
mod placement;
mod session_cookie;
mod socket;

pub(crate) use forward::{LivewireForward, LivewireInbound};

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
        let routes = ctx.state::<PluginRoutes>()?;
        routes.ws_with_get(
            &self.endpoint,
            move |socket, connection| socket::websocket(socket, connection, runtime.clone()),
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
            let fabric = ctx.state::<FabricHandle>()?.as_ref().clone();
            let section = ctx.config::<LivewireSection>()?;
            let clustered = fabric.is_clustered();
            let recovery = section.recovery().mode.resolve(clustered);
            let forward_on = section.forward().enabled.resolve(clustered);
            runtime.recovery(recovery);
            let forward_section = section.forward();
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
                );
                runtime.addressing(forwarder.addressing());
                runtime.prewarm_assets();
                let inbound = forwarder.inbound();
                let forwarder: Arc<LivewireForward> = ctx.provide(forwarder)?;
                ctx.provide(inbound)?;
                Some(forwarder)
            } else {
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

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        self.runtime.begin_drain();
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
