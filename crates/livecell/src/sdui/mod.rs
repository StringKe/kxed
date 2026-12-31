//! kxed Server-Driven UI framework 的 schema 层：`Schema` 声明契约、字段、布局、动作与 `ElementKind` 主题槽位。

macro_rules! closure_builders {
    ($($(#[$attr:meta])* $name:ident($arg:ident: $ty:ty) $(=> $wrap:ident)?;)+) => {
        $(
            $(#[$attr])*
            pub fn $name(mut self, $arg: impl IntoClosure<$ty>) -> Self {
                self.$name = $($wrap)?($arg.into_closure());
                self
            }
        )+
    };
}

pub mod account;
pub mod action_bar;
pub mod actions;
pub mod anchor;
pub mod bundles;
pub mod card;
mod close_button;
mod directive;
pub mod display;
pub mod feedback;
pub mod fields;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use notification::fuzz as fuzz_entry;
pub mod i18n;
pub mod icons;
pub mod infolist;
pub mod json_view;
pub mod layouts;
pub mod list;
pub mod markdown;
pub mod media;
pub mod menu;
pub mod notification;
pub mod overlay;
pub mod pagination;
pub mod panel;
mod render;
pub mod resource;
pub(crate) mod rich_text;
mod sanitize;
pub mod schema;
pub mod state_catalog;
pub mod table;
pub(crate) mod temporal;
pub mod time;
pub mod timeline;
pub mod tree;
pub mod value;
pub mod versioning;
pub mod widgets;

#[cfg(test)]
pub(crate) mod csp_subset;
#[cfg(test)]
mod tests;

#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use crate::LiveBrowser;
/// 异构组件 `Schema` 构造宏，支持混合不同 `SchemaComponent` 类型。
#[macro_export]
macro_rules! schema {
    () => {
        $crate::sdui::Schema::new()
    };
    ($($item:expr),+ $(,)?) => {{
        let mut schema = $crate::sdui::Schema::new();
        $(schema = schema.component($item);)+
        schema
    }};
}

pub use crate::{
    ALPINE_VERSION, ASSET_VERSION, AddressError, AssetCollector, AssetDescriptor,
    AssetDescriptorSource, AssetDirError, AssetOverrideReport, AssetPublishReport, AssetSource,
    Assets, AttrBag, AuthorizeReason, BoxView, Catalog, CatalogBuilder, ClientKind, ClientMessage,
    ClusterRelay, CommandError, CommandTransport, CompiledView, ComponentBox, ComponentCall,
    ComponentEvent, ComponentFuture, ComponentOperation, ComponentUpdate, ConnectOutcome,
    ConnectedPage, DEFAULT_MAX_HTML_BYTES, DEFAULT_MAX_OPERATIONS, DEFAULT_MAX_RESPONSE_BYTES,
    DETACHED_PAGE, DecodedMessage, Dispatch, Document, DocumentError, DynView, Effect,
    EffectDelivery, EncodedResponse, EvalMode, EventCtx, FIELD_ADD, FIELD_APPEND, FIELD_DATE,
    FIELD_DUPLICATE, FIELD_LOAD_MORE, FIELD_NEXT, FIELD_PREV, FIELD_REMOVE, FIELD_REORDER,
    FIELD_SELECT, FIELD_TOGGLE, FieldErrors, GlobalAttributes, HeadTag, HtmlBuffer, HtmlElement,
    I18nError, ImportRequest, LOCALE_COOKIE, Language, Layout, Lazy, LiveComponent, LiveError,
    LiveErrorKind, LiveNotice, LiveResult, LiveResultExt, LiveStream, LiveTest, LivecellLimits,
    LivecellMetricsSnapshot, LivecellRuntime, LocalAddressing, Locale, LocaleInputs,
    MAX_BROWSER_ASSET_KEY_BYTES, MAX_BROWSER_ASSETS, MAX_BROWSER_DISPATCH_PARAMS,
    MAX_BROWSER_DISPATCHES, MAX_BROWSER_EFFECT_KIND_BYTES, MAX_BROWSER_EFFECTS,
    MAX_BROWSER_HTML_BYTES, MAX_BROWSER_JSON_ARRAY_ITEMS, MAX_BROWSER_JSON_DEPTH,
    MAX_BROWSER_JSON_NODES, MAX_BROWSER_JSON_OBJECT_PROPERTIES, MAX_BROWSER_JSON_STRING_BYTES,
    MAX_BROWSER_OPERATIONS, MAX_BROWSER_RESPONSE_BYTES, MAX_BROWSER_RESPONSE_CHUNKS,
    MAX_BROWSER_RETURNS, MAX_BROWSER_SAFE_INTEGER, MAX_BROWSER_URL_BYTES,
    MAX_BROWSER_WIRE_FIELD_BYTES, MAX_CLIENT_MESSAGE_BYTES, MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH,
    MAX_FIELD_PATH_SEGMENTS, MAX_REMOUNT_TARGET_BYTES, MAX_TOPIC_MESSAGE_BYTES, MessageArg,
    MountCtx, MountError, MountReason, MountedPage, NavigationAuthorizeRequest,
    NavigationAuthorizer, NavigationDecision, NoticeCopy, NotificationRecord, NotificationRenderer,
    OwnedProcedures, PROTOCOL_VERSION, PageAddressing, PageChrome, PageLanguage, PreEscaped,
    ProcedureInfo, ProcedureKind, ProcedureRunner, ProcedureUsage, Procedures, ProtocolError,
    PushReplay, PushTransport, QueryCtx, REQUIRED_CSP, RUNTIME_JS, RelayFrame, RelayTarget,
    RemountReason, Remounted, RenderCtx, RenderOperation, RenderSink, RenderSsr, RenderSsrExt,
    RuntimeError, STYLE_CSS, Script, ScriptOrder, ServerMessage, SessionFuture, SessionPush,
    SessionRelay, Slot, StreamAt, StreamItem, StreamSpec, Style, THEME_ATTRIBUTE,
    THEME_STORAGE_KEY, Text, TopicMessage, UpdatePart, UploadCredentials, UploadCtx, UploadHandler,
    UploadLocality, UploadRequest, UploadReservation, UploadTokenKey, UploadedFile, View,
    ViewAsset, Viewer, ViewerProfile, ViewerTenant, WarnWindow, action_builders,
    action_chrome_builders, action_control_builders, action_hidden_label_builders,
    action_keybinding_builders, action_modal_builders, check_asset_directory, column_builders,
    column_common_builders, column_edit_builders, column_link_builders, column_text_builders,
    columns, command_ack_frame, component_asset_builders, content_hash, current_procedures,
    current_upload_ctx, entries, entry_builders, entry_common_builders, entry_slot_builder,
    entry_slot_builders, escape_attr_into, escape_text_into, field_alpine_builders,
    field_asset_builders, field_builders, field_class_builders, field_input_attribute_builders,
    field_layout_builders, field_live_builders, field_reactivity_builders, field_slot_builder,
    field_slot_builders, field_state_builders, field_ui_state_builders, field_validation_builders,
    field_visibility_builders, is_command_ack_requested, is_recording_procedure_uses,
    is_safe_attr_name, is_safe_url, kxed_view, layout_columns_builders, layout_span_builders,
    probe_frame_id, probe_page_uses, record_procedure_use, schema, script, store, style, url, view,
    widget_chrome_builders,
};

pub use account::{
    AccountForm, AccountInput, AccountNavItem, AccountPage, GlobalSearch, GlobalSearchError,
    GlobalSearchSource, GlobalSearchState, SearchEvent, SearchLoader, SearchQuery, SearchResult,
    SearchStatus, SimplePage, TenantChoice, TenantSubmit, TenantSwitcher, UserMenu, search_loader,
};
pub use action_bar::{ActionBar, ActionBarPosition, ActionBarTexts};
pub use actions::{
    Action, ActionChrome, ActionDiagnostic, ActionGroup, ActionGroupAlignment, ActionIcon,
    ActionOutcome, ActionPlacement, ActionRecords, ActionSet, ActionTrigger, Button, CopyButton,
    CreateAction, DeleteAction, DiagnosticHealth, EditAction, Link, MODAL_FIELD_ROOT, Modal,
    PostForm, ReplicateAction, ToggleAction, ViewAction, modal_field, modal_open_field,
    modal_scope,
};
pub use anchor::{Anchor, AnchorDirection, AnchorLink, AnchorVariant};
pub use card::{Card, CardSection};
pub(crate) use close_button::close_link;
pub use close_button::{CloseVariant, close_button};
pub use display::{
    Badge, BadgeVariant, Burger, Code, Divider, DividerLabelPosition, DividerOrientation,
    EmptyValue, Indicator, IndicatorPosition, MoneyValue, NumberFormatter, PhonePreview, QrCode,
    Tag, TextBlock, TextWeight, format_number, render_qr_svg,
};
pub use feedback::{
    Alert, AlertKind, EmptyState, LoadingOverlay, OfflineNotice, Progress, ProgressKind,
    ProgressStatus, ResultStatus, ResultView, RingProgress, RingSection, SemiCircleLabelPosition,
    SemiCircleOrientation, SemiCircleProgress, Skeleton, SkeletonBlock, Spin, StatusView,
    ViewState,
};
#[cfg(feature = "fly")]
pub use fields::AsyncOptionsInput;
pub use fields::{
    Autocomplete, AutocompleteOption, Cascader, CascaderOption, MaskInput, MentionOption,
    MentionQuery, Mentions, PinInput, PinInputType, Transfer, TransferItem,
};
pub use fields::{
    Builder, BuilderBlock, BuilderType, CLEAR_ACTION_SENTINEL, Checkbox, CheckboxGroup,
    CheckboxList, CheckboxOption, ClearableChange, CodeEditor, CodeSyntax, ColorPicker,
    DEFAULT_IMAGE_MIME_TYPES, DatePicker, DateTimePicker, FilePanelLayout, FileUpload, FormEffect,
    GridDirection, Hidden, ImageUpload, IntoAccept, KeyValue, KeyValueEntry, MarkdownButton,
    MarkdownEditor, MoneyInput, NumberInput, Placeholder, Radio, RadioOption, RemoteOptionsPage,
    RemoteOptionsQuery, Repeater, RepeaterColumn, RepeaterItem, RichText, RichTextTool,
    SECRET_EXISTING_SENTINEL, SECRET_MASK_PLACEHOLDER, SecretInput, Select, SelectOption, Slider,
    TagsInput, TextInput, Textarea, TimePicker, Toggle, ToggleButtonOption, ToggleButtons,
    TreeSelect,
};
pub use fields::{CalendarLevel, DateRange, RangePicker};
pub use fields::{Chip, ChipGroup, ChipOption, Rating, SegmentedControl, SegmentedOption};
pub use icons::{Icon, IntoIcon};
pub use infolist::DescriptionsLayout;
pub use infolist::{
    BooleanEntry, CodeEntry, ColorEntry, DateEntry, Entry, EntryAlign, EntryDefault, EntryWeight,
    IconEntry, ImageEntry, Infolist, InfolistEntry, KeyValuesEntry, ListEntry, MoneyEntry,
    MultiMoneyEntry, NumberEntry, PreparedEntry, RepeatableColumn, RepeatableEntry, Split,
    TextEntry, UrlEntry,
};
pub use json_view::{JsonColumn, JsonEntry, JsonView, render_json};
pub use kxed_utils::money::{Currency, Money, MoneyError};
pub use layouts::{
    COLLAPSE_FIELD_ROOT, Collapse, CollapseChange, CollapsePanel, FlowStep, FlowSteps, StepStatus,
    StepsVariant, TabPlacement, TabsType,
};
pub use layouts::{
    Fieldset, FlexAlign, FlexJustify, FusedGroup, Grid, GridColumns, Group, LocalizedLocale,
    LocalizedTabs, SECTION_FIELD_ROOT, Section, Stack, Step, TAB_KEY, Tab, Tabs, Wizard,
    WizardPosition, observe_wizard, tab_url_key,
};
pub use list::{List, ListPaging, ListState, ListTexts};
pub use markdown::{MarkdownBody, markdown_body, markdown_to_html};
pub use media::{Avatar, AvatarGroup, Image, ImageFit};
pub use menu::{Menu, MenuItem, MenuPlacement};
pub use notification::{
    DEFAULT_NOTIFICATION_LIMIT, LEVEL_DANGER, LEVEL_INFO, LEVEL_SUCCESS, LEVEL_WARNING,
    Notification, NotificationDuration, NotificationPosition, NotificationTheme,
    notification_renderer,
};
pub use overlay::{
    Affix, AffixPosition, DRAWER_FIELD_ROOT, Drawer, DrawerPlacement, DrawerToggle, HoverCard,
    OverlayPlacement, OverlaySize, Popconfirm, Popover, Tooltip, drawer_field,
};
pub use pagination::{
    PAGINATION_FIELD_ROOT, PageItem, Pagination, PaginationEvent, PaginationState, PaginationTexts,
    page_items,
};
pub use panel::{
    AllowAllNavigation, AppLayout, Brand, Breadcrumb, BreadcrumbItem, ContentWidth,
    DEFAULT_NAVIGATION_LABEL, NAVIGATION_CONCURRENCY, Navigation, NavigationAccess,
    NavigationAccessFn, NavigationActive, NavigationBadge, NavigationGroup, NavigationItem,
    NavigationMode, PageLayout, PanelLayout, ResolvedGroup, ResolvedItem, ResolvedNavigation,
    RouteSkeleton, SubNavigation, ThemeSwitch, navigation_access, navigation_badge_html,
    navigation_badge_name_html, navigation_badge_name_target, navigation_badge_target,
};
pub use render::{
    AttrBagExt, SchemaRender, push_assets, push_script, push_style, render_to_string,
    render_with_assets, stylesheet,
};
pub use resource::{
    Dashboard, FieldChange, FormChangeCtx, FormState, ResourcePage, SchemaEventOutcome,
    page_message, render_form,
};
pub use rich_text::{RichTextDefaults, RichTextEdition, RichTextPreset};
pub use sanitize::sanitize_html;
pub use schema::dehydrate::Value;
pub use schema::{
    AsField, AsyncFieldHook, ChoiceControlKind, Closure, ClosureCtx, Color, ColumnSpan, Condition,
    Dehydrate, Dehydrator, ElementKind, Field, FieldChrome, FieldHookError, FieldMutations,
    FieldReactivity, FieldSlots, FieldUpdateCtx, FieldUpdateInput, IconPosition, IntoClosure,
    IntoFieldHookOutcome, IntoFieldMutationsOutcome, IntoSchema, IntoSchemaSlot, LiveBinding,
    PositionDefault, PreparedField, Rule, Schema, SchemaComponent, SchemaComponentExt, SchemaNode,
    SchemaSlot, SchemaSource, Size, StateAttributes, StateAttrs, StateTrigger, Surface,
    SyncFieldHook, TextTransform, ThemeMode, Validator, Variant,
};
pub use state_catalog::{StateCatalog, StateSpec};
pub use table::{
    ActionSelectColumn, ActionToggleColumn, AdvancedSearch, AdvancedSearchPanel,
    AdvancedSearchPresentation, BadgeColumn, BarFilter, BatchKey, BatchTextFilter, BooleanColumn,
    BoundRowAction, COMPOSITE_PREFIX, CheckboxColumn, ColorColumn, Column, ColumnAlign, ColumnEdit,
    ColumnFixed, ColumnOption, CompositeFilter, CustomFilter, DEFAULT_PER_PAGE,
    DEFAULT_VISIBLE_FILTERS, DRAFT_PREFIX, DRAFT_SEARCH, DateColumn, DateFilter, DateRangeFilter,
    DateRangeKey, FILTER_RESET, FILTER_SUBMIT, FILTERS_SEGMENT, FilterBar, FilterKey, FilterKeySet,
    FilterOption, FilterSection, FilterState, FilterTexts, FilterTier, FilterValueError,
    FilterValueErrorKind, FiltersLayout, IconColumn, ImageColumn, KEY_COLUMNS, KEY_FILTER_REF,
    KEY_FILTERS_OPEN, KEY_GROUP, KEY_GROUP_DIRECTION, LightFilter, LoadStatus, MAX_PER_PAGE,
    MAX_SEARCH_CHARS, MAX_URL_FILTER_VALUE_BYTES, MemoryRecords, MoneyColumn, MultiMoneyColumn,
    NumberColumn, NumberInputColumn, NumberRange, NumberRangeFilter, NumberRangeKey, PageCursors,
    PreparedColumn, PreparedFilter, ProcedureRecords, ProcedureRecordsExt, ProgressColumn,
    QueryFilter, REORDER_SEGMENT, RatingColumn, Record, RecordError, RecordGroup, RecordLink,
    RecordLoader, RecordPage, RecordSource, RowActionBindings, SEARCH_PREFIX, SearchTab,
    SearchTabs, SelectColumn, SelectFilter, SharedRecordSource, SortDirection, Table,
    TableCapabilities, TableColumn, TableDensity, TableEdit, TableEvent, TableFilter, TableGroup,
    TablePagination, TableQuery, TableReorder, TableSort, TableState, TableUrl, TagListColumn,
    TernaryFilter, TextColumn, TextFilter, TextFilterMatch, TextInputColumn, ToggleColumn,
    UtcDateRange, column_style, filter_advanced_style, filter_layout_style, list_input,
    parse_batch_items, record_failure, record_loader, record_page, selected_keys, viewer_scope,
};
pub use temporal::{TemporalColumnKind, TimestampUnit};
pub use time::{TimeDisplay, TimeStyle, render_timestamp, render_timestamp_in_tz};
pub use timeline::{Timeline, TimelineItem, TimelineMode, TimelineSide};
pub use tree::{
    DropPosition, ShowChecked, TREE_FIELD_ROOT, Tree, TreeCheckState, TreeError, TreeEvent,
    TreeLoader, TreeMove, TreeNode, TreeState, conduct, tree_loader,
};
pub use value::{cell_text, css_color, is_truthy, truncate};
pub use versioning::{
    DEFAULT_CONTEXT_LINES, DEFAULT_MAX_DIFF_BYTES, DEFAULT_MAX_DIFF_LINES, DIFF_VIEWER, DiffHunk,
    DiffLine, DiffSummary, DiffViewMode, DiffViewer, FieldDiff, FieldDiffKind, FieldDiffRow,
    LineDiff, LineDiffKind, LineDiffOptions, LineDiffResult, SplitDiffRow, VERSION_BANNER,
    VERSION_COMPARE_BAR, VERSION_TIMELINE, VersionBanner, VersionCompareBar, VersionItem,
    VersionOption, VersionStatus, VersionTimeline, compute_line_diff, format_json_value,
    split_diff_rows,
};
pub use widgets::{
    Bounds, BoxplotGroup, ChartKind, ChartNumberFormat, ChartRenderer, ChartSeries, ChartTheme,
    ChartWidget, ECHARTS_VERSION, GaugeChart, GaugeIndicator, GaugeSweep, HeatmapBackdrop,
    HeatmapOverlay, HeatmapOverlayMode, HeatmapPalette, HeatmapPoint, JsIsland, Plot, ReachSegment,
    SankeyLink, SankeyNode, ScatterPoint, ScatterSeries, SliceLabels, Stat, StatWidget, Widget,
    WidgetChrome, WidgetStatus, Widgets, render_widget, svg_number, tick_label,
};
pub use widgets::{Highlight, Kbd, Spoiler, StatNumber, StatTrend};

#[cfg(test)]
pub(crate) fn strip_kx_anchors(html: &str) -> String {
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("<!--") {
        no_comments.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if (after.starts_with("kx:") || after.starts_with("/kx:"))
            && let Some(end) = after.find("-->")
        {
            rest = &after[end + 3..];
            continue;
        }
        no_comments.push_str("<!--");
        rest = after;
    }
    no_comments.push_str(rest);
    let mut out = String::with_capacity(no_comments.len());
    let mut rest = no_comments.as_str();
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(doctest)]
#[doc = include_str!("../../docs/SDUI.md")]
mod sdui_guide_examples {}
