//! kxed Livecell plugin：把 SDUI runtime 接进 kxed 进程的 lifecycle、HTTP 面与 WebSocket 面。
//! 跨进程投递经 `mesh` 的 SPI 由 host 反向注入，本 package 不认识 Fabric，也不反向依赖 facade。

#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use kxed_livecell::LiveBrowser;
pub use kxed_livecell::{
    batch, check_asset_directory, content_hash, current_procedures, current_upload_ctx,
    diff_blocks, diff_keyed_list, effect, escape_attr_into, escape_text_into, is_safe_attr_name,
    is_safe_url, kxed_view, memo, on_cleanup, signal, view, with_runtime, AddressError,
    AssetCollector, AssetDescriptor, AssetDescriptorSource, AssetDirError, AssetOverrideReport,
    AssetPublishReport, AssetSource, Assets, AttrBag, AuthorizeReason, BinaryPatchFrame,
    BlockArena, BlockSnapshot, BoxView, ClientKind, ClientMessage, CommandError, CommandTransport,
    CompiledView, ComponentBox, ComponentCache, ComponentCall, ComponentEvent, ComponentFuture,
    ComponentOperation, ComponentUpdate, ConnectOutcome, ConnectedPage, DecodedMessage, DepEpoch,
    DepStore, DepTracker, Dispatch, Document, DocumentError, DynView, DynamicSlot, Effect,
    EffectDelivery, EvalMode, EventCtx, FieldErrors, GlobalAttributes, HeadTag, HtmlBuffer,
    HtmlElement, HydrateManifest, ImportRequest, JsonPatchFrame, KeyedItemSnapshot, KeyedPatchOp,
    Layout, Lazy, ListKey, LiveComponent, LiveError, LiveErrorKind, LiveNotice, LiveResult,
    LiveResultExt, LiveStream, LiveTest, LivecellLimits, LivecellMetricsSnapshot, LivecellRuntime,
    LocalAddressing, Memo, MountCtx, MountError, MountReason, MountedPage,
    NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision, NoticeCopy,
    NotificationRecord, NotificationRenderer, OwnedProcedures, PageAddressing, PageChrome,
    PatchFlags, PatchOp, PreEscaped, ProcedureInfo, ProcedureKind, ProcedureRunner, ProcedureUsage,
    Procedures, ProtocolError, PushReplay, PushTransport, QueryCtx, ReactiveLimits, RemountReason,
    Remounted, RenderCtx, RenderOperation, RenderSink, RenderSsr, RenderSsrExt, RuntimeError,
    ScopedRuntime, Script, ScriptOrder, ServerMessage, Signal, Slot, SlotId, StaticDocumentOptions,
    StreamAt, StreamItem, StreamSpec, Style, SubmitRejection, SubmitRejectionHook,
    SubmitRejectionKind, TopicMessage, UpdatePart, UploadCredentials, UploadCtx, UploadHandler,
    UploadLocality, UploadRequest, UploadReservation, UploadTokenKey, UploadedFile, View,
    ViewAsset, Viewer, ViewerProfile, ViewerTenant, WireTemplateDef, WireTemplateId,
    ALPINE_VERSION, ASSET_VERSION, FIELD_ADD, FIELD_APPEND, FIELD_DATE, FIELD_DUPLICATE,
    FIELD_LOAD_MORE, FIELD_NEXT, FIELD_PREV, FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT,
    FIELD_TOGGLE, MAX_TOPIC_MESSAGE_BYTES, PROTOCOL_VERSION, REQUIRED_CSP, RUNTIME_JS, STYLE_CSS,
    THEME_ATTRIBUTE, THEME_STORAGE_KEY,
};
pub use kxed_livecell::{hooks, i18n::negotiate, script, store, style, url};
pub use kxed_livecell::{
    Catalog, CatalogBuilder, I18nError, Language, Locale, LocaleInputs, MessageArg, PageLanguage,
    Text, LOCALE_COOKIE,
};
/// schema 层：`sdui` feature 打开后可用。它整体 re-export runtime 层，因此产品页面只从这一个 module 取类型。
#[cfg(feature = "livecell-sdui")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-sdui")))]
pub mod sdui {
    pub use kxed_livecell::sdui::*;
}

mod app_ctx;
mod assembly;
mod assets;
mod builder;
mod capability;
mod cluster;
mod commands;
mod config;
#[cfg(feature = "livecell-fly")]
mod cron_ops;
mod ctx;
mod error_response;
#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly")))]
pub use cron_ops::{CronAdmin, CronSchedulePageView, CronScheduleView, CronSchedulesResource};
#[cfg(all(feature = "livecell-fly", feature = "notify"))]
mod notify_ops;
#[cfg(all(feature = "livecell-fly", feature = "notify"))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "livecell-fly", feature = "notify"))))]
pub use notify_ops::{
    NotifyAdmin, NotifyChannelView, NotifyChannelsResource, NotifyDeadLetterPageView,
    NotifyDeadLetterView, NotifyDeadLettersResource, StoreNotifyAdmin, DEFAULT_NOTIFY_OPS_ACTION,
};
#[cfg(feature = "livecell-fly")]
mod fly;
#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly")))]
pub use fly::{
    app_launcher_router, apply_switcher_entries, filter_switcher_entries,
    fly_access_schema_fragment, into_resource_error, is_loopback_url, is_public_https_url,
    is_safe_switcher_url, is_strict_production_app, register_audit_log_presenter,
    register_submit_rejection_hook, render_app_launcher_html, AccountHook, AccountIdentifier,
    AccountPageCtx, AccountPageKind, AccountPageOutcome, AppLauncherCard, AppLauncherConfig,
    AsyncAccountHookRegistry, AuditExtraColumnKind, AuditLogExtraColumn, AuditLogPresenter,
    FlyAccountCapability, FlyAccountConfig, FlyAccountPlugin, FlyAccountResourceError, FlyAccounts,
    FlyActor, FlyAdmin, FlyConfig, FlyDevLoginConfig, FlyIdentityService, FlyRecordAudit,
    FlySsoConfig, FlySsoRevocationConfig, FlyStatelessSpokePlugin, FlyTwoFactor, LoginFieldConfig,
    OverrideHookMode, PasswordHasher, PasswordParams, RecoveryCodeEntry, RequireTotpPolicy,
    SecurityStamp, SsoRevocationCheck, SsoRevocationMode, SsoStrictOriginCheck,
    SsoUnavailablePolicy, StatelessSsoClaims, SwitcherAppEntry, SwitcherAppsRequest,
    SwitcherAppsSnapshot, SwitcherPublishFailure, SwitcherPublishReport, Tenancy, TotpEngine,
    TotpSealer, FLY_APP_ACCESS_ACTION, FLY_PANEL_ACCESS_ACTION, USERNAME_TAKEN_CODE,
};
#[cfg(feature = "livecell-fly-seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly-seaorm")))]
pub use fly::{
    AccountTables, AccountTablesError, FlyDatabaseAccountPlugin, FlyPanels, SeaOrmAuditLog,
    TotpVault,
};
#[cfg(all(feature = "livecell-fly", feature = "mesh"))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "livecell-fly", feature = "mesh"))))]
pub use fly::{
    FlySwitcherHub, FlySwitcherSpoke, MESH_METHOD_SWITCHER_APPS, MESH_TOPIC_SWITCHER_UPDATED,
};
pub(crate) mod fanout;
mod forward;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod hardening;
mod head;
mod http;
mod lifecycle;
mod live_error;
mod locale;
pub mod mesh;
mod metrics;
pub(crate) mod notify;
#[cfg(feature = "livecell-object-store")]
mod object_upload;
#[cfg(feature = "livecell-object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-object-store")))]
pub use object_upload::{ObjectStoreUploadConfig, ObjectStoreUploads};
mod placement;
mod policy;
#[cfg(test)]
mod policy_tests;
mod procedures;
#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
mod public_paths;
mod request_viewer;
mod route_authz;
mod session_cookie;
mod shutdown;
mod socket;
mod sse;
mod sweep;
mod trace;
pub(crate) use crate::sync;
#[cfg(all(test, feature = "livecell-fly"))]
mod tests;
mod upload_scope;
mod viewer_grants;
mod viewer_identity;
#[cfg(test)]
mod warn_count;

pub use crate::i18n::RequestLanguage;
pub use app_ctx::{LivecellAppCtx, PageCallError};
pub use config::{
    AssetConfig, ForwardConfig, LivecellConfig, LivecellCookieConfig, LivecellSwitchMode,
    RecoveryConfig,
};
pub use ctx::{AppCtxLivecell, Livecell};
pub use error_response::runtime_error_of;
pub use forward::{InboxFuture, LivecellForward, LivecellInbound};
pub use head::page_head_tags;
pub use http::not_found_page;
pub use lifecycle::LivecellCapability;
pub use live_error::into_live_error;
pub use metrics::{idle_metrics, runtime_metrics};
pub use procedures::LiveProcedures;
pub use request_viewer::RequestViewer;
pub use sse::{sse_response, sse_response_with_heartbeat, SseWriteError, SseWriter};

pub(crate) use assembly::{
    as_checked_viewer, as_viewer, ctx_viewer, guard_viewer, identity_unavailable, page_guard,
};
pub(crate) use commands::{handle_detached, remount_detached, CommandTasks};
use error_response::{reject_app_error, runtime_app_error, runtime_error_response};

/// 为脱离 HTTP `AuthLayer` 的单次 Livecell 回合（WS 命令/首帧/推送、跨节点转发命令）开启与 HTTP POST 一致的回合级认证与授权闭包缓存，回合结束即释放。
#[cfg(feature = "auth")]
pub(crate) async fn with_turn_auth_caches<F: std::future::Future>(future: F) -> F::Output {
    crate::auth::request_cache::scope(crate::auth::engine::closure_cache::scope(future)).await
}

#[cfg(not(feature = "auth"))]
pub(crate) async fn with_turn_auth_caches<F: std::future::Future>(future: F) -> F::Output {
    future.await
}

pub struct LivecellPlugin {
    endpoint: String,
    hosts: Vec<String>,
    runtime: LivecellRuntime,
    layout: Layout,
    catalog: Option<Catalog>,
    app: LivecellAppCtx,
    cache_max_age: std::time::Duration,
    #[cfg(feature = "livecell-object-store")]
    object_store_uploads: bool,
}
