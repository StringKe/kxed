pub use kxed_livewire::actions;
pub use kxed_livewire::elements;
pub use kxed_livewire::fields;
pub use kxed_livewire::layouts;
pub use kxed_livewire::schema;
pub use kxed_livewire::{html, script, style};
pub use kxed_livewire::{
    Action, AssetDescriptor, AssetDescriptorSource, AssetSource, Assets, Builder, BuilderBlock,
    BuilderType, Button, Checkbox, CheckboxList, CheckboxOption, ClientKind, Closure, ClosureCtx,
    Color, ColorPicker, CommandError, ComponentCall, ComponentEvent, ComponentFuture,
    ComponentOperation, ComponentUpdate, DatePicker, DateTimePicker, Dispatch, Document,
    DocumentError, Effect, EventContext, Fieldset, FileUpload, Grid, Group, HeadTag, Hidden, Html,
    IntoClosure, KeyValue, KeyValueEntry, Layout, Link, LiveBinding, LiveComponent, Modal,
    MountContext, MountError, MountedPage, Notification, NotificationRenderer, NumberInput,
    Placeholder, QueryContext, Radio, RadioOption, RenderContext, Repeater, RepeaterItem,
    RuntimeConfig, RuntimeError, Schema, Script, ScriptOrder, Section, Select, SelectOption,
    ServerMessage, Size, Slider, Slot, Step, Style, Tab, Tabs, TagsInput, TextInput, Textarea,
    TimePicker, Toggle, ToggleButtonOption, ToggleButtons, TopicAuthorizer, UploadCredentials,
    UploadHandler, UploadRequest, UploadedFile, Variant, Viewer, Wizard, ALPINE_VERSION,
    ASSET_VERSION, FIELD_ADD, FIELD_LOAD_MORE, FIELD_NEXT, FIELD_PREV, FIELD_REMOVE, FIELD_REORDER,
    FIELD_SELECT, PROTOCOL_VERSION, STYLE_CSS,
};

use crate::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDrain, PluginFuture, PluginShutdown, PluginStart,
};
use crate::{AppErr, Identity, PluginRoutes};
use axum::extract::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_livewire::LivewireRuntime;

mod assets;
mod http;
mod session_cookie;
mod socket;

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

    pub fn with_config(config: RuntimeConfig) -> Result<Self, String> {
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
                graphs.merge_main(http::router(&endpoint, runtime, layout))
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

fn runtime_error_response(error: RuntimeError) -> axum::response::Response {
    let status = runtime_status(&error);
    (
        status,
        Json(serde_json::json!({ "error": error.to_string() })),
    )
        .into_response()
}

fn mount_error_response(error: MountError) -> axum::response::Response {
    let status = match error {
        MountError::NotFound => StatusCode::NOT_FOUND,
        MountError::Capacity | MountError::Draining => StatusCode::SERVICE_UNAVAILABLE,
        MountError::ResourceLimit { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        MountError::Component(_) => StatusCode::UNPROCESSABLE_ENTITY,
        MountError::PrivateTopicUnauthorized | MountError::SessionUnauthorized => {
            StatusCode::FORBIDDEN
        }
        MountError::InvalidPath
        | MountError::DuplicatePath(_)
        | MountError::AmbiguousPath { .. }
        | MountError::TooManyTopics
        | MountError::Entropy
        | MountError::TokenCollision
        | MountError::SessionUnavailable => StatusCode::INTERNAL_SERVER_ERROR,
    };
    http::json_bytes(
        status,
        serde_json::to_vec(&serde_json::json!({ "error": error.to_string() }))
            .expect("Livewire mount error JSON"),
    )
}

pub(super) fn runtime_app_error(error: RuntimeError) -> AppErr {
    AppErr::new(runtime_status(&error), error.to_string())
}

fn runtime_status(error: &RuntimeError) -> StatusCode {
    match error {
        RuntimeError::PageNotFound => StatusCode::NOT_FOUND,
        RuntimeError::Unauthorized => StatusCode::FORBIDDEN,
        RuntimeError::NotificationNotFound => StatusCode::NOT_FOUND,
        RuntimeError::Revision { .. } | RuntimeError::EventIdConflict => StatusCode::CONFLICT,
        RuntimeError::InvalidNavigation
        | RuntimeError::InvalidNotification
        | RuntimeError::InvalidUpload
        | RuntimeError::InvalidMessage => StatusCode::BAD_REQUEST,
        RuntimeError::Navigation(MountError::NotFound) => StatusCode::NOT_FOUND,
        RuntimeError::Navigation(_) => StatusCode::UNPROCESSABLE_ENTITY,
        RuntimeError::ResourceLimit { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        RuntimeError::ConnectRequired => StatusCode::BAD_REQUEST,
        RuntimeError::Entropy | RuntimeError::SessionNotFound | RuntimeError::TokenCollision => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        RuntimeError::UnsupportedKind | RuntimeError::Component(_) | RuntimeError::Upload(_) => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        RuntimeError::UploadUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        RuntimeError::InvalidResponse(_) | RuntimeError::Serialization(_) => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

fn reject_app_error(error: crate::Reject) -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("Livewire connection rejected output: {error:?}"),
    )
}
