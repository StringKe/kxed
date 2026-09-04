pub mod actions;
mod address;
mod asset;
#[path = "protocol/error.rs"]
mod command_error;
mod document;
pub mod elements;
pub mod fields;
mod html;
pub mod layouts;
mod live;
mod markup;
mod notification;
mod page;
#[cfg(test)]
mod product_tests;
mod protocol;
mod render;
mod runtime;
pub mod schema;
mod upload;
mod url;

pub use actions::{Action, Button, Link, Modal};
pub use address::{AddressError, LocalAddressing, PageAddressing};
pub use asset::{
    content_hash, AssetDescriptor, AssetDescriptorSource, AssetSource, Assets, Script, ScriptOrder,
    Style,
};
pub use command_error::CommandError;
pub use document::{Document, DocumentError, HeadTag, Slot};
pub use fields::{
    Builder, BuilderBlock, BuilderType, Checkbox, CheckboxList, CheckboxOption, ColorPicker,
    DatePicker, DateTimePicker, FileUpload, Hidden, KeyValue, KeyValueEntry, NumberInput,
    Placeholder, Radio, RadioOption, Repeater, RepeaterItem, Select, SelectOption, Slider,
    TagsInput, TextInput, Textarea, TimePicker, Toggle, ToggleButtonOption, ToggleButtons,
};
pub use html::{escape_attribute, escape_text, Html};
pub use layouts::{Fieldset, Grid, Group, Section, Step, Tab, Tabs, Wizard};
pub use live::{
    ComponentEvent, ComponentFuture, ComponentOperation, EventContext, LiveComponent, MountContext,
    MountReason, QueryContext, TopicAuthorizer, Viewer,
};
#[doc(hidden)]
pub use markup::append_html;
pub use notification::{Notification, NotificationRenderer};
pub use page::{Layout, ALPINE_VERSION, ASSET_VERSION, REQUIRED_CSP, RUNTIME_JS, STYLE_CSS};
pub use protocol::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, Dispatch, Effect, ProtocolError,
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
pub use render::RenderContext;
pub use runtime::{
    ClusterRelay, ConnectOutcome, ConnectedPage, EffectDelivery, LivewireLimits, LivewireRuntime,
    MountError, MountedPage, NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision,
    NavigationDecisionFuture, RelayFrame, RelayTarget, Remounted, RuntimeError, SessionPush,
    UploadCredentials,
};
pub use schema::{
    Closure, ClosureCtx, Color, ElementKind, IntoClosure, IntoSchema, LiveBinding, RenderOperation,
    Schema, SchemaComponent, SchemaNode, SchemaSource, Size, Variant, FIELD_ADD, FIELD_LOAD_MORE,
    FIELD_NEXT, FIELD_PREV, FIELD_REMOVE, FIELD_REORDER, FIELD_SELECT,
};
pub use upload::{UploadFuture, UploadHandler, UploadRequest, UploadedFile};

use elements::*;
