#![cfg_attr(docsrs, feature(doc_cfg))]

mod address;
mod asset;
mod document;
pub mod elements;
mod html;
pub mod i18n;
mod live;
mod markup;
mod notification;
mod page;
mod protocol;
mod render;
mod runtime;
pub mod store;
mod testing;
#[cfg(test)]
mod testing_tests;
mod upload;
pub mod url;
mod warn_window;

pub use address::{AddressError, LocalAddressing, PageAddressing};
pub use asset::{
    check_asset_directory, content_hash, AssetDescriptor, AssetDescriptorSource, AssetDirError,
    AssetOverrideReport, AssetPublishReport, AssetSource, Assets, Script, ScriptOrder, Style,
};
pub use document::{Document, DocumentError, HeadTag, Slot, THEME_ATTRIBUTE, THEME_STORAGE_KEY};
pub use elements::{DomEvent, EventAction};
pub use html::{escape_attribute, escape_text, Html};
pub use i18n::{
    Catalog, CatalogBuilder, I18nError, Locale, LocaleInputs, MessageArg, Text, LOCALE_COOKIE,
};
pub use live::{
    install_viewer_profile_source, ComponentBox, ComponentEvent, ComponentFuture,
    ComponentOperation, EventContext, LiveComponent, LiveError, LiveErrorKind, LiveResult,
    LiveResultExt, MountContext, MountReason, PageChrome, QueryContext, TopicAuthorizer, Viewer,
    ViewerProfile, ViewerProfileSource, ViewerTenant,
};
#[doc(hidden)]
pub use markup::append_html;

#[doc(hidden)]
pub mod __private {
    pub use crate::asset::{CompiledAsset, CompiledRemote};
    pub use inventory;
}
pub use notification::{NotificationRecord, NotificationRenderer};
pub use page::{Layout, ALPINE_VERSION, ASSET_VERSION, REQUIRED_CSP, RUNTIME_JS, STYLE_CSS};
pub use protocol::{
    command_ack_frame, command_ack_requested, probe_frame_id, ClientKind, ClientMessage,
    CommandError, ComponentCall, ComponentUpdate, DecodedMessage, Dispatch, Effect, ProtocolError,
    RemountReason, ServerMessage, DEFAULT_MAX_HTML_BYTES, DEFAULT_MAX_OPERATIONS,
    DEFAULT_MAX_RESPONSE_BYTES, MAX_BROWSER_ASSETS, MAX_BROWSER_ASSET_KEY_BYTES,
    MAX_BROWSER_DISPATCHES, MAX_BROWSER_DISPATCH_PARAMS, MAX_BROWSER_EFFECTS,
    MAX_BROWSER_EFFECT_KIND_BYTES, MAX_BROWSER_HTML_BYTES, MAX_BROWSER_JSON_ARRAY_ITEMS,
    MAX_BROWSER_JSON_DEPTH, MAX_BROWSER_JSON_NODES, MAX_BROWSER_JSON_OBJECT_PROPERTIES,
    MAX_BROWSER_JSON_STRING_BYTES, MAX_BROWSER_OPERATIONS, MAX_BROWSER_RESPONSE_BYTES,
    MAX_BROWSER_RESPONSE_CHUNKS, MAX_BROWSER_RETURNS, MAX_BROWSER_SAFE_INTEGER,
    MAX_BROWSER_URL_BYTES, MAX_BROWSER_WIRE_FIELD_BYTES, MAX_CLIENT_MESSAGE_BYTES, MAX_FIELD_INDEX,
    MAX_FIELD_PATH_GROWTH, MAX_FIELD_PATH_SEGMENTS, MAX_REMOUNT_TARGET_BYTES, PROTOCOL_VERSION,
};
pub use render::{RenderContext, RenderOperation};
pub use runtime::{
    AuthorizeReason, ClusterRelay, ConnectOutcome, ConnectedPage, EffectDelivery, EncodedResponse,
    LivecellLimits, LivecellRuntime, LivecellStats, MountError, MountedPage,
    NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision, RelayFrame, RelayTarget,
    Remounted, RuntimeError, SessionPush, TopicMessage, UploadCredentials, UploadReservation,
    UploadTokenKey, MAX_TOPIC_MESSAGE_BYTES,
};
pub use store::{
    FIELD_ADD, FIELD_APPEND, FIELD_DATE, FIELD_DUPLICATE, FIELD_LOAD_MORE, FIELD_NEXT, FIELD_PREV,
    FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT, FIELD_TOGGLE,
};
pub use testing::LiveTest;
pub use upload::{UploadHandler, UploadLocality, UploadRequest, UploadedFile};
#[doc(hidden)]
pub use warn_window::WarnWindow;

use elements::*;
