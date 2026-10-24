//! kxed Livecell plugin：把 SDUI runtime 接进 kxed 进程的 lifecycle、HTTP 面与
//! WebSocket 面。跨进程投递经 `mesh` 的 SPI 由 host 反向注入，本 package 不认识
//! Fabric，也不反向依赖 facade。

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use kxed_livecell::LiveBrowser;
pub use kxed_livecell::{elements, html, i18n::negotiate, script, store, style};
pub use kxed_livecell::{
    AddressError, AssetDescriptor, AssetDescriptorSource, AssetDirError, AssetOverrideReport,
    AssetPublishReport, AssetSource, Assets, AuthorizeReason, ClientKind, ClientMessage,
    CommandError, ComponentBox, ComponentCall, ComponentEvent, ComponentFuture, ComponentOperation,
    ComponentUpdate, ConnectOutcome, ConnectedPage, Dispatch, Document, DocumentError, Effect,
    EventCtx, HeadTag, Html, Layout, LiveComponent, LiveError, LiveErrorKind, LiveNotice,
    LiveResult, LiveResultExt, LiveTest, LivecellLimits, LivecellMetricsSnapshot, LivecellRuntime,
    LocalAddressing, MountCtx, MountError, MountReason, MountedPage, NoticeCopy,
    NotificationRecord, NotificationRenderer, PageAddressing, PageChrome, QueryCtx, RenderCtx,
    RenderOperation, RuntimeError, Script, ScriptOrder, ServerMessage, Slot, StreamAt, Style,
    TopicAuthorizer, TopicMessage, UploadCredentials, UploadHandler, UploadLocality, UploadRequest,
    UploadTokenKey, UploadedFile, Viewer, ViewerProfile, ViewerTenant, ALPINE_VERSION,
    ASSET_VERSION, FIELD_ADD, FIELD_APPEND, FIELD_DATE, FIELD_DUPLICATE, FIELD_LOAD_MORE,
    FIELD_NEXT, FIELD_PREV, FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT, FIELD_TOGGLE,
    MAX_TOPIC_MESSAGE_BYTES, PROTOCOL_VERSION, REQUIRED_CSP, STYLE_CSS, THEME_ATTRIBUTE,
    THEME_STORAGE_KEY,
};
pub use kxed_livecell::{
    Catalog, I18nError, Language, Locale, LocaleInputs, MessageArg, PageLanguage, Text,
    LOCALE_COOKIE,
};
/// schema 层：`sdui` feature 打开后可用。它整体 re-export runtime 层，因此产品页面只从这一个 module 取类型。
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
use kxed_plugin_i18n::I18nConfig;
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
mod error_response;
#[cfg(feature = "fly")]
mod fly;
#[cfg(feature = "fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
pub use fly::{
    into_resource_error, FlyAccountConfig, FlyAccountPlugin, FlyAccountResourceError, FlyAccounts,
    FlyActor, FlyAdmin, FlyRecordAudit, FlyTwoFactor, USERNAME_TAKEN_CODE,
};
#[cfg(feature = "fly-seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "fly-seaorm")))]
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
#[cfg(feature = "object-store")]
mod object_upload;
#[cfg(feature = "object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
pub use object_upload::{ObjectStoreUploadConfig, ObjectStoreUploads};
mod placement;
mod policy;
#[cfg(test)]
mod policy_tests;
mod request_viewer;
mod route_authz;
mod session_cookie;
mod shutdown;
mod socket;
mod sweep;
#[cfg(all(test, feature = "fly"))]
mod tests;
mod topic_bridge;
mod upload_scope;
#[cfg(test)]
mod warn_count;

pub use app_ctx::{LivecellAppCtx, PageCallError};
pub use config::{
    AssetConfig, ForwardConfig, LivecellConfig, LivecellCookieConfig, LivecellSwitchMode,
    RecoveryConfig,
};
pub use ctx::{AppCtxLivecell, Livecell};
pub use error_response::runtime_error_of;
pub use forward::{InboxFuture, LivecellForward, LivecellInbound};
pub use kxed_plugin_i18n::RequestLanguage;
pub use live_error::into_live_error;
pub use metrics::{idle_metrics, runtime_metrics};
pub use request_viewer::RequestViewer;

pub(crate) use assembly::{as_viewer, guard_viewer, identity_unavailable, page_guard};
use assembly::{guard_mesh_topology, installed_mesh, validate_cross_limits, validate_endpoint};
use builder::{default_catalog, i18n_setup_error};
pub(crate) use commands::{handle_detached, remount_detached, CommandTasks};
use error_response::{reject_app_error, runtime_app_error, runtime_error_response};

pub struct LivecellPlugin {
    endpoint: String,
    runtime: LivecellRuntime,
    layout: Layout,
    catalog: Option<Catalog>,
    app: LivecellAppCtx,
    topic_authorizer: Option<TopicAuthorizer>,
    #[cfg(feature = "object-store")]
    object_store_uploads: bool,
}

impl Plugin for LivecellPlugin {
    /// Livecell 的 start 读 SecurityPlugin 发布的策略（加固校验与代理声明），必须排在它之后。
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
        #[cfg(feature = "fly-seaorm")]
        dependencies.after::<FlyDatabaseAccountPlugin>();
        #[cfg(feature = "object-store")]
        if self.object_store_uploads {
            dependencies.require_capability::<kxed_plugin_object_store::ObjectStoreCapability>();
        }
        // 注册了 I18nPlugin 时 handler 参数 RequestLanguage 用它的目录，Livecell 在它之后才判断要不要补一份。
        dependencies.after::<kxed_plugin_i18n::I18nPlugin>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let section = probe.config::<LivecellConfig>()?;
        assets::check(section.assets())?;
        locale::check_unread_dir(probe)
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
        #[cfg(feature = "object-store")]
        if self.object_store_uploads {
            object_upload::check(probe)?;
        }
        validate_endpoint(&self.endpoint)?;
        self.runtime.config().validate()?;
        socket::validate_limits(self.runtime.config())?;
        let section = probe.config::<LivecellConfig>()?;
        hardening::validate_policy(&self.endpoint, section.content_security_policy())?;
        hardening::validate_body_limits(probe, &self.runtime.config())?;
        let (default_locale, supported) = probe
            .config::<I18nConfig>()?
            .locales()
            .map_err(|error| error.to_string())?;
        let fallback;
        let catalog = match &self.catalog {
            Some(catalog) => catalog,
            None => {
                fallback = default_catalog().map_err(i18n_setup_error)?;
                &fallback
            }
        };
        kxed_livecell::i18n::check_setup(catalog, &default_locale, &supported)
            .map_err(i18n_setup_error)?;
        validate_cross_limits(
            &section,
            &self.runtime.config(),
            section.forward().enabled != LivecellSwitchMode::Off,
            section.recovery().enabled != LivecellSwitchMode::Off,
        )
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let section = ctx.config::<LivecellConfig>()?;
        let (default_locale, supported) = ctx
            .config::<I18nConfig>()?
            .locales()
            .map_err(|error| error.to_string())?;
        let catalog = match self.catalog.take() {
            Some(catalog) => catalog,
            None => default_catalog().map_err(i18n_setup_error)?,
        };
        self.runtime
            .i18n(catalog, default_locale, supported)
            .map_err(i18n_setup_error)?;
        // 资产覆盖与前缀必须在 build 期落地：start 期 layout 会被 clone 进
        // LivecellForward 与 http::router，晚一步两者都拿不到。
        assets::install_with_head(ctx, &mut self.layout, &self.endpoint, section.assets())?;
        let mesh = installed_mesh(&ctx.app_state());
        guard_mesh_topology(&ctx.app_state(), mesh.as_ref())?;
        cluster::forward_mode(&section, &ctx.app_state())
            .should_build_forward(mesh.accepts_public_connections())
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
        locale::provide_language_setup(&ctx, &runtime)?;
        let stats = runtime.clone();
        ctx.require_state::<StatSections>()?
            .register("livecell", move || stat_section(&stats.metrics_snapshot()))?;
        #[cfg(feature = "fly")]
        ctx.provide(FlyRecordAudit::new(
            ctx.config::<kxed_core::audit::AuditConfig>()?
                .actor_id_kind(),
        ))?;
        route_authz::install(&runtime, &ctx.app_state());
        topic_bridge::install(&runtime, &ctx.app_state(), self.topic_authorizer.take());
        #[cfg(feature = "object-store")]
        if self.object_store_uploads {
            object_upload::install(&ctx, &runtime)?;
        }
        upload_scope::guard(&runtime, &ctx.app_state())?;
        let section = ctx.config::<LivecellConfig>()?;
        // 两个限额只有这里拿得到：不注入 engine 就永远停在 engine 默认值上，
        // 配置项与它的范围校验都会变成空承诺。
        runtime.set_host_limits(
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
        cluster::assemble(
            &ctx,
            cluster::ClusterInputs {
                runtime: &runtime,
                layout: &self.layout,
                mesh: installed_mesh(&ctx.app_state()),
                section: &section,
                slot: slot.clone(),
                tasks: &tasks,
            },
        )?;
        let local_gate = Arc::new(http::LocalGate::new(&section.forward()));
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
fn stat_section(stats: &LivecellMetricsSnapshot) -> serde_json::Value {
    serde_json::json!({
        "pages": stats.pages,
        "sessions": stats.sessions,
        "mount_capacity_reject_total": stats.mount_capacity_reject_total,
        "command_busy_reject_total": stats.command_busy_reject_total,
    })
}
