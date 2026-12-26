#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

macro_rules! value_builders {
    ($($(#[$attr:meta])* $name:ident($($arg:ident: $ty:ty)?) => $field:ident = $value:expr;)+) => {
        $(
            $(#[$attr])*
            pub fn $name(mut self $(, $arg: $ty)?) -> Self {
                self.$field = $value;
                self
            }
        )+
    };
}

mod address;
mod asset;
mod document;
#[cfg(feature = "fly")]
pub mod fly;
pub mod hooks;
pub mod i18n;
mod live;
mod notification;
mod page;
mod protocol;
mod render;
mod runtime;
#[cfg(feature = "sdui")]
#[cfg_attr(docsrs, doc(cfg(feature = "sdui")))]
pub mod sdui;
pub mod store;
pub(crate) use kxed_utils::sync;
mod testing;
mod upload;
pub mod url;

pub use address::{AddressError, LocalAddressing, PageAddressing};
pub use asset::{
    AssetDescriptor, AssetDescriptorSource, AssetDirError, AssetOverrideReport, AssetPublishReport,
    AssetSource, Assets, Script, ScriptOrder, Style, check_asset_directory, content_hash,
};
pub use document::{
    Document, DocumentError, DocumentHookMeta, DocumentHooks, HeadTag, Slot, THEME_ATTRIBUTE,
    THEME_STORAGE_KEY,
};
pub use hooks::{
    AccountHook, DashboardHook, DocumentHook, FormHook, HookAccountPageKind, HookAmbient,
    HookLayoutKind, HookPayload, HookResourcePageKind, HookScope, OverlayHook, OverrideHookMode,
    PageHook, PreRenderedHook, RenderHookCtx, RenderHookRegistration, RenderHookRegistry,
    RenderHookRuntime, RenderHookSlot, ResourceHook, ShellHook, TableHook,
};
pub use i18n::{
    Catalog, CatalogBuilder, I18nError, LOCALE_COOKIE, Language, Locale, LocaleInputs, MessageArg,
    PageLanguage, Text,
};
pub use kxed_view::{
    self, Asset as ViewAsset, AssetCollector, AttrBag, BinaryPatchFrame, BlockArena, BlockSnapshot,
    BoxView, CompiledView, ComponentCache, DepEpoch, DepStore, DepTracker, DynView, DynamicSlot,
    EvalMode, GlobalAttributes, HtmlBuffer, HtmlElement, HydrateManifest, JsonPatchFrame,
    KeyedItemSnapshot, KeyedPatchOp, Lazy, ListKey, Memo, PatchFlags, PatchOp, PreEscaped,
    ReactiveLimits, RenderSink, RenderSsr, RenderSsrExt, ScopedRuntime, Signal, SlotId, View,
    WireTemplateDef, WireTemplateId, batch, diff_blocks, diff_keyed_list, effect, escape_attr_into,
    escape_text_into, is_safe_attr_name, is_safe_url, memo, on_cleanup, signal, view, with_runtime,
};
pub use live::{
    ComponentBox, ComponentEvent, ComponentFuture, ComponentOperation, DeniedSubmit, EventCtx,
    FieldErrors, LiveComponent, LiveError, LiveErrorKind, LiveResult, LiveResultExt, LiveStream,
    MountCtx, MountReason, OwnedProcedures, PageChrome, ProcedureInfo, ProcedureKind,
    ProcedureRunner, Procedures, QueryCtx, ResourceMutation, StreamItem, StreamSpec,
    SubmitRejection, SubmitRejectionHook, SubmitRejectionKind, Viewer, ViewerProfile, ViewerTenant,
    current_procedures,
};

#[doc(hidden)]
pub mod __private {
    pub use crate::asset::{CompiledAsset, CompiledRemote};
    pub use inventory;
}
#[doc(hidden)]
pub use kxed_utils::log_gate::WarnWindow;
pub use notification::{LiveNotice, NotificationRecord, NotificationRenderer};
pub use page::{
    ALPINE_VERSION, ASSET_VERSION, CommandTransport, FAVICON_SVG, Layout, NoticeCopy,
    PushTransport, REQUIRED_CSP, RUNTIME_JS, STYLE_CSS, StaticDocumentOptions,
};
pub use protocol::{
    CAP_REGION_PATCH, CAPS_HEADER, ClientKind, ClientMessage, CommandError, ComponentCall,
    ComponentUpdate, DEFAULT_MAX_HTML_BYTES, DEFAULT_MAX_OPERATIONS, DEFAULT_MAX_RESPONSE_BYTES,
    DecodedMessage, Dispatch, Effect, MAX_BROWSER_ASSET_KEY_BYTES, MAX_BROWSER_ASSETS,
    MAX_BROWSER_DISPATCH_PARAMS, MAX_BROWSER_DISPATCHES, MAX_BROWSER_EFFECT_KIND_BYTES,
    MAX_BROWSER_EFFECTS, MAX_BROWSER_HTML_BYTES, MAX_BROWSER_JSON_ARRAY_ITEMS,
    MAX_BROWSER_JSON_DEPTH, MAX_BROWSER_JSON_NODES, MAX_BROWSER_JSON_OBJECT_PROPERTIES,
    MAX_BROWSER_JSON_STRING_BYTES, MAX_BROWSER_OPERATIONS, MAX_BROWSER_RESPONSE_BYTES,
    MAX_BROWSER_RESPONSE_CHUNKS, MAX_BROWSER_RETURNS, MAX_BROWSER_SAFE_INTEGER,
    MAX_BROWSER_URL_BYTES, MAX_BROWSER_WIRE_FIELD_BYTES, MAX_CLIENT_MESSAGE_BYTES, MAX_FIELD_INDEX,
    MAX_FIELD_PATH_GROWTH, MAX_FIELD_PATH_SEGMENTS, MAX_REMOUNT_TARGET_BYTES, PROTOCOL_VERSION,
    ProtocolError, RemountReason, ServerMessage, StreamAt, UpdatePart, command_ack_frame,
    has_region_patch_cap, is_command_ack_requested, is_region_patch_requested, probe_frame_id,
};
pub use render::{RenderCtx, RenderOperation};
pub use runtime::{
    AuthorizeReason, ClusterRelay, ConnectOutcome, ConnectedPage, DETACHED_PAGE, EffectDelivery,
    EncodedResponse, LivecellLimits, LivecellMetricsSnapshot, LivecellRuntime,
    MAX_TOPIC_MESSAGE_BYTES, MountError, MountedPage, NavigationAuthorizeRequest,
    NavigationAuthorizer, NavigationDecision, ProcedureUsage, PushReplay, RelayFrame, RelayTarget,
    Remounted, RuntimeError, SessionFuture, SessionPush, SessionRelay, TopicMessage,
    UploadCredentials, UploadReservation, UploadTokenKey, carry_region_patch_cap,
    current_client_region_patch_cap, with_region_patch_cap,
};
pub use runtime::{is_recording_procedure_uses, probe_page_uses, record_procedure_use};
#[cfg(feature = "sdui")]
#[cfg_attr(docsrs, doc(cfg(feature = "sdui")))]
pub use sdui::{Icon, IntoIcon};
pub use store::{
    FIELD_ADD, FIELD_APPEND, FIELD_DATE, FIELD_DUPLICATE, FIELD_LOAD_MORE, FIELD_NEXT, FIELD_PREV,
    FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT, FIELD_TOGGLE,
};
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use testing::LiveBrowser;
pub use testing::LiveTest;
pub use upload::{
    ImportRequest, UploadCtx, UploadHandler, UploadLocality, UploadRequest, UploadedFile,
    current_upload_ctx,
};
