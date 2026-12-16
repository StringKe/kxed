// facade-omit: into_resource_error
/// `kxed-livecell::fly` 整体再导出；Resource service 用的 host 侧错误映射也放在这里，与 `ResourceError` 同一处导入。
#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly")))]
pub mod fly {
    pub use kxed_livecell::fly::*;
    pub use kxed_macros::{FlyForm, FlyRecord, FlyResource};
    pub use kxed_plugins::livecell::into_resource_error;
}
#[cfg(feature = "livecell-sdui")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-sdui")))]
pub use kxed_plugins::livecell::sdui;
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use kxed_plugins::livecell::LiveBrowser;
pub use kxed_plugins::livecell::{
    check_asset_directory, content_hash, current_procedures, current_upload_ctx, hooks,
    idle_metrics, into_live_error,
    kxed_view, mesh, negotiate, not_found_page, page_head_tags, runtime_error_of, runtime_metrics,
    script, sse_response, sse_response_with_heartbeat, store, style, url, AddressError,
    AppCtxLivecell, AssetConfig, AssetDescriptor, AssetDescriptorSource, AssetDirError,
    AssetOverrideReport, AssetPublishReport, AssetSource, Assets, AuthorizeReason, Catalog,
    CatalogBuilder, ClientKind, ClientMessage, CommandError, CommandTransport, ComponentBox,
    ComponentCall, ComponentEvent, ComponentFuture, ComponentOperation, ComponentUpdate,
    ConnectOutcome, ConnectedPage, DecodedMessage, Dispatch, Document, DocumentError, Effect,
    EffectDelivery, EventCtx, FieldErrors, ForwardConfig, HeadTag, I18nError, InboxFuture,
    Language, Layout, LiveComponent, LiveError, LiveErrorKind, LiveNotice, LiveProcedures,
    LiveResult, LiveResultExt, LiveStream, LiveTest, Livecell, LivecellAppCtx, LivecellConfig,
    LivecellCookieConfig, LivecellForward, LivecellInbound, LivecellLimits,
    LivecellMetricsSnapshot, LivecellPlugin, LivecellRuntime, LivecellSwitchMode, LocalAddressing,
    Locale, LocaleInputs, MessageArg, MountCtx, MountError, MountReason, MountedPage,
    NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision, NoticeCopy,
    NotificationRecord, NotificationRenderer, OwnedProcedures, PageAddressing, PageCallError,
    PageChrome, PageLanguage, ProcedureInfo, ProcedureKind, ProcedureRunner, ProcedureUsage,
    Procedures, ProtocolError, PushReplay, PushTransport, QueryCtx, RecoveryConfig, RemountReason,
    Remounted, RenderCtx, RenderOperation, RequestLanguage, RequestViewer, RuntimeError, Script,
    ScriptOrder, ServerMessage, Slot, SseWriteError, SseWriter, StaticDocumentOptions, StreamAt,
    StreamItem, StreamSpec, Style, SubmitRejection, SubmitRejectionHook, SubmitRejectionKind, Text,
    TopicMessage, UploadCredentials, UploadCtx, UploadHandler,
    UploadLocality, UploadRequest, UploadReservation, UploadTokenKey, UploadedFile, Viewer,
    ViewerProfile, ViewerTenant, ALPINE_VERSION, ASSET_VERSION, FIELD_ADD, FIELD_APPEND,
    FIELD_DATE, FIELD_DUPLICATE, FIELD_LOAD_MORE, FIELD_NEXT, FIELD_PREV, FIELD_REMOVE,
    FIELD_REORDER, FIELD_SELECT, FIELD_TOGGLE, LOCALE_COOKIE, MAX_TOPIC_MESSAGE_BYTES,
    PROTOCOL_VERSION, REQUIRED_CSP, RUNTIME_JS, STYLE_CSS, THEME_ATTRIBUTE, THEME_STORAGE_KEY,
};
#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly")))]
pub use kxed_plugins::livecell::{
    app_launcher_router, apply_switcher_entries, filter_switcher_entries,
    fly_access_schema_fragment, into_resource_error, is_loopback_url, is_public_https_url,
    is_safe_switcher_url, is_strict_production_app, register_audit_log_presenter,
    register_submit_rejection_hook, render_app_launcher_html, AccountHook, AccountIdentifier,
    AccountPageCtx, AccountPageKind, AccountPageOutcome, AppLauncherCard, AppLauncherConfig,
    AsyncAccountHookRegistry, AuditExtraColumnKind, AuditLogExtraColumn, AuditLogPresenter,
    CronAdmin, CronSchedulePageView, CronScheduleView, CronSchedulesResource, FlyAccountConfig,
    FlyAccountPlugin, FlyAccountResourceError, FlyAccounts, FlyActor, FlyAdmin, FlyConfig,
    FlyDevLoginConfig, FlyRecordAudit, FlySsoConfig, FlySsoRevocationConfig,
    FlyStatelessSpokePlugin, FlyTwoFactor, LoginFieldConfig, OverrideHookMode, PasswordHasher,
    PasswordParams, RecoveryCodeEntry, RequireTotpPolicy, SecurityStamp, SsoRevocationCheck,
    SsoRevocationMode, SsoStrictOriginCheck, SsoUnavailablePolicy, StatelessSsoClaims,
    SwitcherAppEntry, SwitcherAppsRequest, SwitcherAppsSnapshot, Tenancy, TotpEngine, TotpSealer,
    FLY_APP_ACCESS_ACTION, FLY_PANEL_ACCESS_ACTION, USERNAME_TAKEN_CODE,
};
#[cfg(all(feature = "livecell-fly", feature = "mesh"))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "livecell-fly", feature = "mesh"))))]
pub use kxed_plugins::livecell::{
    FlySwitcherHub, FlySwitcherSpoke, MESH_METHOD_SWITCHER_APPS, MESH_TOPIC_SWITCHER_UPDATED,
};
#[cfg(all(feature = "livecell-fly", feature = "notify"))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "livecell-fly", feature = "notify"))))]
pub use kxed_plugins::livecell::{
    NotifyAdmin, NotifyChannelView, NotifyChannelsResource, NotifyDeadLetterPageView,
    NotifyDeadLetterView, NotifyDeadLettersResource, StoreNotifyAdmin, DEFAULT_NOTIFY_OPS_ACTION,
};
#[cfg(feature = "livecell-fly-seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly-seaorm")))]
pub use kxed_plugins::livecell::{
    AccountTables, AccountTablesError, FlyDatabaseAccountPlugin, FlyPanels, SeaOrmAuditLog,
    TotpVault,
};
#[cfg(feature = "livecell-object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-object-store")))]
pub use kxed_plugins::livecell::{ObjectStoreUploadConfig, ObjectStoreUploads};
pub use kxed_view::{
    batch, diff_blocks, diff_keyed_list, effect, escape_attr_into, escape_text_into,
    is_safe_attr_name, is_safe_url, memo, on_cleanup, signal, view, with_runtime,
    Asset as ViewAsset, AssetCollector, AttrBag, BinaryPatchFrame, BlockArena, BlockSnapshot,
    BoxView, CompiledView, ComponentCache, DepEpoch, DepStore, DepTracker, DynView, DynamicSlot,
    EvalMode, GlobalAttributes, HtmlBuffer, HtmlElement, HydrateManifest, JsonPatchFrame,
    KeyedItemSnapshot, KeyedPatchOp, Lazy, ListKey, Memo, PatchFlags, PatchOp, PreEscaped,
    ReactiveLimits, RenderSink, RenderSsr, RenderSsrExt, ScopedRuntime, Signal, SlotId, View,
    WireTemplateDef, WireTemplateId,
};
