//! kxed Livecell plugin：把 SDUI runtime 接进 kxed 进程的 lifecycle、HTTP 面与
//! WebSocket 面。跨进程投递经 `mesh` 的 SPI 由 host 反向注入，本 package 不认识
//! Fabric，也不反向依赖 facade。

#![cfg_attr(docsrs, feature(doc_cfg))]

pub use kxed_livecell::elements;
pub use kxed_livecell::i18n::negotiate;
pub use kxed_livecell::store;
pub use kxed_livecell::{html, script, style};
pub use kxed_livecell::{
    install_viewer_profile_source, AddressError, AssetDescriptor, AssetDescriptorSource,
    AssetDirError, AssetOverrideReport, AssetPublishReport, AssetSource, Assets, AuthorizeReason,
    ClientKind, ClientMessage, CommandError, ComponentBox, ComponentCall, ComponentEvent,
    ComponentFuture, ComponentOperation, ComponentUpdate, ConnectOutcome, ConnectedPage, Dispatch,
    Document, DocumentError, Effect, EventContext, HeadTag, Html, Layout, LiveComponent, LiveError,
    LiveErrorKind, LiveResult, LiveResultExt, LiveTest, LivecellLimits, LivecellRuntime,
    LivecellStats, LocalAddressing, MountContext, MountError, MountReason, MountedPage,
    NotificationRecord, NotificationRenderer, PageAddressing, PageChrome, QueryContext,
    RenderContext, RenderOperation, RuntimeError, Script, ScriptOrder, ServerMessage, Slot, Style,
    TopicAuthorizer, TopicMessage, UploadCredentials, UploadHandler, UploadLocality, UploadRequest,
    UploadTokenKey, UploadedFile, Viewer, ViewerProfile, ViewerProfileSource, ViewerTenant,
    ALPINE_VERSION, ASSET_VERSION, FIELD_ADD, FIELD_APPEND, FIELD_DATE, FIELD_DUPLICATE,
    FIELD_LOAD_MORE, FIELD_NEXT, FIELD_PREV, FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT,
    FIELD_TOGGLE, MAX_TOPIC_MESSAGE_BYTES, PROTOCOL_VERSION, REQUIRED_CSP, STYLE_CSS,
    THEME_ATTRIBUTE, THEME_STORAGE_KEY,
};
pub use kxed_livecell::{
    Catalog, I18nError, Locale, LocaleInputs, MessageArg, Text, LOCALE_COOKIE,
};

/// schema 层：`sdui` feature 打开后可用。它整体 re-export runtime 层，
/// 因此产品页面只从这一个 module 取类型。
#[cfg(feature = "sdui")]
#[cfg_attr(docsrs, doc(cfg(feature = "sdui")))]
pub mod sdui {
    pub use kxed_livecell_sdui::*;
}

use axum::extract::Json;
use axum::response::IntoResponse;
use kxed_core::command::StatSections;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::WsRoutes;
use std::sync::Arc;

mod app_ctx;
mod assembly;
mod assets;
mod builder;
mod capability;
mod cluster;
mod commands;
mod config;
mod ctx;
mod errors;
#[cfg(feature = "fly")]
mod fly;
#[cfg(feature = "fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
pub use fly::{
    resource_error_of, FlyAccountConfig, FlyAccountPlugin, FlyAccounts, FlyAdmin, FlyRecordAudit,
    USERNAME_TAKEN_CODE,
};
#[cfg(feature = "fly-database")]
#[cfg_attr(docsrs, doc(cfg(feature = "fly-database")))]
pub use fly::{FlyDatabaseAccountPlugin, FlyPanels};
pub(crate) mod fanout;
mod forward;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod hardening;
mod http;
mod live_error;
mod locale;
pub mod mesh;
mod metrics;
pub(crate) mod notify;
#[cfg(feature = "upload-object-store")]
mod object_upload;
#[cfg(feature = "upload-object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "upload-object-store")))]
pub use object_upload::{ObjectStoreUploadSettings, ObjectStoreUploads};
mod placement;
mod policy;
#[cfg(test)]
mod policy_tests;
mod route_authz;
mod session_cookie;
mod shutdown;
mod socket;
mod sweep;
#[cfg(all(test, feature = "fly"))]
mod tests;
mod upload_scope;
#[cfg(test)]
mod warn_count;

pub use app_ctx::{LivecellAppCtx, PageCallError};
pub use config::{
    AssetSettings, ForwardSettings, I18nSettings, LivecellSection, RecoverySettings,
    SessionCookieSettings, SwitchMode, TrustedProxyMode,
};
pub use ctx::AppCtxLivecell;
pub use forward::{InboxFuture, LivecellForward, LivecellInbound};
pub use live_error::live_error_of;
pub use metrics::{idle_metrics, runtime_metrics};
pub use notify::LivecellFanout;

pub(crate) use assembly::{as_viewer, guard_viewer, identity_unavailable, page_guard};
use assembly::{guard_mesh_topology, installed_mesh, validate_cross_limits, validate_endpoint};
pub(crate) use commands::{handle_detached, remount_detached, CommandTasks};
use errors::{mount_error_response, reject_app_error, runtime_app_error, runtime_error_response};

pub struct LivecellPlugin {
    endpoint: String,
    runtime: LivecellRuntime,
    layout: Layout,
    catalog: Option<Catalog>,
    app: LivecellAppCtx,
    #[cfg(feature = "upload-object-store")]
    object_store_uploads: bool,
}

impl Plugin for LivecellPlugin {
    /// Livecell 的 start 读 SecurityPlugin 发布的策略（转发头信任），必须排在它之后。
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        #[cfg(feature = "security")]
        dependencies.after::<kxed_plugin_security::SecurityPlugin>();
        // navigate/remount 的目标路径要按 AuthorizationPlugin 的策略重新裁决，
        // 裁决入口必须在 Livecell start 之前进入 AppState。
        #[cfg(feature = "authz")]
        dependencies.after::<kxed_plugin_authz::AuthorizationPlugin>();
        #[cfg(feature = "auth")]
        dependencies.after::<kxed_plugin_auth::AuthPlugin>();
        // Panel 的 access 经 FlyAccounts 校验：账户先于 page 装好，shutdown 时 page 先 drop 再卸载账户。
        #[cfg(feature = "fly")]
        dependencies.after::<FlyAccountPlugin>();
        #[cfg(feature = "fly-database")]
        dependencies.after::<FlyDatabaseAccountPlugin>();
        #[cfg(feature = "upload-object-store")]
        if self.object_store_uploads {
            dependencies.require_capability::<kxed_plugin_object_store::ObjectStoreCapability>();
        }
        let _ = dependencies;
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let section = probe.config::<LivecellSection>()?;
        assets::check(section.assets())?;
        Ok(())
    }

    fn routes(
        &self,
        _config: &kxed_core::ConfigRepository,
    ) -> PluginResult<Vec<kxed_core::command::RouteInfo>> {
        Ok(self.route_table())
    }

    /// auto 可能在运行期才打开，转发与恢复限额按「可能开启」校验。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        #[cfg(feature = "upload-object-store")]
        if self.object_store_uploads {
            object_upload::check(probe)?;
        }
        validate_endpoint(&self.endpoint)?;
        self.runtime.config().validate()?;
        socket::validate_limits(self.runtime.config())?;
        let section = probe.config::<LivecellSection>()?;
        hardening::validate_policy(&self.endpoint, section.content_security_policy())?;
        hardening::validate_body_limits(probe, &self.runtime.config())?;
        let (default_locale, supported) = section
            .i18n()
            .locales()
            .map_err(|error| error.to_string())?;
        let empty = Catalog::empty();
        kxed_livecell::i18n::check_setup(
            self.catalog.as_ref().unwrap_or(&empty),
            &default_locale,
            &supported,
        )
        .map_err(|error| format!("livecell.i18n: {error}"))?;
        validate_cross_limits(
            &section,
            &self.runtime.config(),
            section.forward().enabled != SwitchMode::Off,
            section.recovery().mode != SwitchMode::Off,
        )
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let section = ctx.config::<LivecellSection>()?;
        let (default_locale, supported) = section
            .i18n()
            .locales()
            .map_err(|error| error.to_string())?;
        let catalog = self.catalog.take().unwrap_or_else(Catalog::empty);
        self.runtime
            .i18n(catalog, default_locale, supported)
            .map_err(|error| format!("livecell.i18n: {error}"))?;
        // 资产覆盖与前缀必须在 build 期落地：start 期 layout 会被 clone 进
        // LivecellForward 与 http::router，晚一步两者都拿不到。
        assets::install(&mut self.layout, section.assets())?;
        let mesh = installed_mesh(&ctx.app_state());
        guard_mesh_topology(&ctx.app_state(), mesh.as_ref())?;
        cluster::forward_mode(&section, &ctx.app_state())
            .forward_builds(mesh.accepts_public_connections())
            .map_err(|error| error.to_string())?;
        let runtime = ctx.provide(self.runtime.clone())?;
        // WS 路由只能在 build 期挂上，而转发器到 start 期才存在：槽位在此
        // 占位，forward 激活时填充。槽位为空时走纯本地路径。
        let forward_slot = ctx.provide(socket::ForwardSlot::new())?;
        let slot = forward_slot.clone();
        let uploads = capability::upload_deadlines(&*ctx.config_repository()?)?;
        let capability = capability::body(
            &self.runtime.config(),
            section.recovery().max_store_bytes,
            uploads,
        );
        let routes = ctx.require_state::<WsRoutes>()?;
        routes.ws_with_get(
            &self.endpoint,
            move |socket| socket::websocket(socket, runtime.clone(), slot.clone()),
            // limits 只有 build 期拿得到：GET 是浏览器唯一的能力发现入口，
            // 不返回它浏览器只能按硬编码常量截断请求。
            move |_request| {
                let body = capability.clone();
                async move { Json(body).into_response() }
            },
        )
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.app.install(kxed_core::AppCtx::new(ctx.app_state()));
        let runtime = ctx.require_state::<LivecellRuntime>()?;
        let stats = runtime.clone();
        ctx.require_state::<StatSections>()?
            .register("livecell", move || stat_section(&stats.stats()))?;
        #[cfg(feature = "fly")]
        ctx.provide(FlyRecordAudit::new(
            ctx.config::<kxed_core::audit::AuditConfig>()?
                .actor_id_kind(),
        ))?;
        route_authz::install(&runtime, &ctx.app_state());
        #[cfg(feature = "upload-object-store")]
        if self.object_store_uploads {
            object_upload::install(&ctx, &runtime)?;
        }
        upload_scope::guard(&runtime, &ctx.app_state())?;
        let section = ctx.config::<LivecellSection>()?;
        // 两个限额只有这里拿得到：不注入 engine 就永远停在 engine 默认值上，
        // 配置项与它的范围校验都会变成空承诺。
        runtime.host_limits(
            section.recovery().max_store_bytes,
            section.forward().max_pending_uploads,
        )?;
        let tasks = ctx.tasks()?;
        tasks.reserve_after_drain(
            shutdown::DRAIN_RESERVE_FRACTION,
            shutdown::DRAIN_RESERVE_FLOOR,
        );
        let slot = ctx.require_state::<socket::ForwardSlot>()?;
        slot.install_commands(tasks.clone());
        let trusts_forwarded = section.forward().trusted_proxy.resolve(&ctx.app_state());
        cluster::assemble(
            &ctx,
            cluster::ClusterInputs {
                runtime: &runtime,
                layout: &self.layout,
                mesh: installed_mesh(&ctx.app_state()),
                section: &section,
                slot: slot.clone(),
                tasks: &tasks,
                trusts_forwarded,
            },
        )?;
        let local_gate = Arc::new(http::LocalGate::new(&section.forward(), trusts_forwarded));
        let csp = hardening::csp_layer(&section)?;
        let endpoint = self.endpoint.clone();
        let layout = self.layout.clone();
        let secure_cookie = section.session_cookie().secure;
        let sweep_runtime = runtime.clone();
        let sweep_interval = runtime.sweep_interval();
        let stop = ctx.stop_token();
        ctx.spawn("livecell-page-sweep", async move {
            sweep::run(sweep_runtime, sweep_interval, stop).await;
            Ok(())
        })?;
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            let locale_runtime = runtime.clone();
            let router = http::router(&endpoint, runtime, layout, slot, local_gate, tasks);
            let router = locale::switch_route(router, &endpoint, locale_runtime, secure_cookie);
            graphs.merge_main(session_cookie::finalize(router, secure_cookie).layer(csp))
        })
    }

    /// transport 在 begin_drain 停止接纳、到自己的 drain 才关连接并等满窗口；Livecell 必须同一轮停止接纳，
    /// 否则这段窗口里经 mesh 转发的首屏、重挂与握手仍会在本机建新 page。已有 page 照常服务到 drain。
    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.runtime.begin_drain();
        if let Ok(forward) = ctx.require_state::<LivecellForward>() {
            forward.attachments().close();
        }
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        // drain 中的进程不再为远端连接保活 page：全部 attachment 立即回收，
        // 各节点的浏览器会重连到存活节点并按 recovery 合同原地重挂。
        if let Ok(forward) = ctx.require_state::<LivecellForward>() {
            forward.attachments().reap_all();
        }
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        shutdown::run(&self.runtime, ctx)
            .await
            .map_err(|error| error.to_string().into())
    }
}

/// management `/stat` 的 `plugins.livecell` 段：page 只在持有它的进程里，各节点分别报告。
fn stat_section(stats: &LivecellStats) -> serde_json::Value {
    serde_json::json!({
        "pages": stats.pages,
        "sessions": stats.sessions,
        "capacity_rejected": stats.capacity_rejected,
        "command_busy_rejected": stats.command_busy_rejected,
    })
}
