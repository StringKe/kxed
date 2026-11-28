//! kxed Server-Driven UI framework 的 schema 层：`Schema` 声明契约、字段、布局、动作与 `ElementKind` 主题槽位。runtime 层 `kxed-livecell` 在这里整体 re-export，只依赖本 crate 即可写完整页面。

#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod account;
pub mod action_bar;
pub mod actions;
pub mod anchor;
pub mod card;
pub mod display;
pub mod feedback;
pub mod fields;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use notification::fuzz as fuzz_entry;
pub mod i18n;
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
mod sanitize;
pub mod schema;
pub mod table;
pub mod timeline;
pub mod tree;
pub mod value;
pub mod widgets;

#[cfg(test)]
mod csp_subset;
#[cfg(test)]
mod tests;

pub use kxed_livecell::*;

pub use account::{
    search_loader, AccountForm, AccountInput, AccountPage, GlobalSearch, GlobalSearchError,
    GlobalSearchSource, GlobalSearchState, SearchEvent, SearchLoader, SearchQuery, SearchResult,
    SearchStatus, SimplePage, TenantChoice, TenantSubmit, TenantSwitcher, UserMenu,
};
pub use action_bar::{ActionBar, ActionBarPosition, ActionBarTexts};
pub use actions::{
    modal_field, modal_scope, Action, ActionChrome, ActionGroup, ActionGroupAlignment,
    ActionOutcome, ActionPlacement, ActionSet, ActionTrigger, Button, CreateAction, DeleteAction,
    EditAction, Link, Modal, ReplicateAction, ViewAction, MODAL_FIELD_ROOT,
};
pub use anchor::{Anchor, AnchorDirection, AnchorLink, AnchorVariant};
pub use card::{Card, CardSection};
pub use display::{
    format_number, Badge, BadgeVariant, Code, Divider, DividerLabelPosition, DividerOrientation,
    Indicator, IndicatorPosition, NumberFormatter, Tag,
};
pub use feedback::{
    Alert, AlertKind, EmptyState, LoadingOverlay, OfflineNotice, Progress, ProgressKind,
    ProgressStatus, ResultStatus, ResultView, RingProgress, RingSection, SemiCircleLabelPosition,
    SemiCircleOrientation, SemiCircleProgress, Skeleton, SkeletonBlock, Spin, StatusView,
    ViewState,
};
pub use fields::{
    Autocomplete, AutocompleteOption, Cascader, CascaderOption, MaskInput, MentionOption,
    MentionQuery, Mentions, PinInput, PinInputType, Transfer, TransferItem,
};
pub use fields::{
    Builder, BuilderBlock, BuilderType, Checkbox, CheckboxList, CheckboxOption, CodeEditor,
    CodeSyntax, ColorPicker, DatePicker, DateTimePicker, FilePanelLayout, FileUpload,
    GridDirection, Hidden, KeyValue, KeyValueEntry, MarkdownButton, MarkdownEditor, NumberInput,
    Placeholder, Radio, RadioOption, Repeater, RepeaterColumn, RepeaterItem, RichText,
    RichTextTool, RichTextToolGroup, Select, SelectOption, Slider, TagsInput, TextInput, Textarea,
    TimePicker, Toggle, ToggleButtonOption, ToggleButtons, TreeSelect,
};
pub use fields::{CalendarLevel, DateRange, RangePicker};
pub use fields::{Chip, ChipGroup, ChipOption, Rating, SegmentedControl, SegmentedOption};
pub use infolist::DescriptionsLayout;
pub use infolist::{
    BooleanEntry, CodeEntry, ColorEntry, Entry, EntryAlign, EntryDefault, EntryWeight, IconEntry,
    ImageEntry, Infolist, InfolistEntry, KeyValuesEntry, ListEntry, NumberEntry, PreparedEntry,
    RepeatableEntry, Split, TextEntry, UrlEntry,
};
pub use json_view::{render_json, JsonColumn, JsonEntry, JsonView};
pub use layouts::{
    observe_wizard, tab_url_key, Fieldset, FusedGroup, Grid, GridColumns, Group, Section, Step,
    Tab, Tabs, Wizard, WizardPosition, SECTION_FIELD_ROOT, TAB_KEY,
};
pub use layouts::{
    Collapse, CollapseChange, CollapsePanel, FlowStep, FlowSteps, StepStatus, StepsVariant,
    TabPlacement, TabsType, COLLAPSE_FIELD_ROOT,
};
pub use list::{List, ListPaging, ListState, ListTexts};
pub use markdown::{markdown_body, markdown_to_html};
pub use media::{Avatar, AvatarGroup, Image, ImageFit};
pub use menu::{Menu, MenuItem, MenuPlacement};
pub use notification::{
    notification_renderer, Notification, NotificationDuration, NotificationTheme,
    DEFAULT_NOTIFICATION_LIMIT, LEVEL_DANGER, LEVEL_INFO, LEVEL_SUCCESS, LEVEL_WARNING,
};
pub use overlay::{
    drawer_field, Affix, AffixPosition, Drawer, DrawerPlacement, DrawerToggle, HoverCard,
    OverlayPlacement, OverlaySize, Popconfirm, Popover, Tooltip, DRAWER_FIELD_ROOT,
};
pub use pagination::{
    page_items, PageItem, Pagination, PaginationEvent, PaginationState, PaginationTexts,
    PAGINATION_FIELD_ROOT,
};
pub use panel::{
    navigation_access, navigation_badge_html, navigation_badge_name_html,
    navigation_badge_name_target, navigation_badge_target, AllowAllNavigation, Brand, Breadcrumb,
    BreadcrumbItem, ContentWidth, Navigation, NavigationAccess, NavigationAccessFn,
    NavigationActive, NavigationBadge, NavigationGroup, NavigationItem, NavigationMode,
    PanelLayout, ResolvedGroup, ResolvedItem, ResolvedNavigation, RouteSkeleton, SubNavigation,
    ThemeSwitch, DEFAULT_NAVIGATION_LABEL, NAVIGATION_CONCURRENCY,
};
pub use render::SchemaRender;
pub use resource::{page_message, render_form, Dashboard, FormState, ResourcePage};
pub use sanitize::sanitize_html;
pub use schema::dehydrate::Value;
pub use schema::{
    AsField, ChoiceControlKind, Closure, ClosureCtx, Color, ColumnSpan, Condition, Dehydrate,
    Dehydrator, ElementKind, Field, FieldChrome, FieldSlots, IconPosition, IntoClosure, IntoSchema,
    LiveBinding, PreparedField, Rule, Schema, SchemaComponent, SchemaNode, SchemaSource, Size,
    StateAttributes, StateAttrs, StateTrigger, Surface, TextTransform, ThemeMode, Validator,
    Variant,
};
pub use table::{
    column_style, filter_layout_style, list_input, record_failure, record_loader, record_page,
    selected_keys, BadgeColumn, CheckboxColumn, ColorColumn, Column, ColumnAlign, ColumnEdit,
    ColumnFixed, ColumnOption, CustomFilter, DateColumn, DateRangeFilter, FilterOption,
    FilterState, FilterTexts, FiltersLayout, IconColumn, ImageColumn, LightFilter, LoadStatus,
    MemoryRecords, NumberColumn, PageCursors, PreparedColumn, PreparedFilter, ProcedureRecords,
    ProcedureRecordsExt, ProgressColumn, QueryFilter, RatingColumn, Record, RecordError,
    RecordGroup, RecordLink, RecordLoader, RecordPage, RecordSource, SelectColumn, SelectFilter,
    SharedRecordSource, SortDirection, Table, TableCapabilities, TableColumn, TableDensity,
    TableEdit, TableEvent, TableFilter, TableGroup, TablePagination, TableQuery, TableReorder,
    TableSort, TableState, TableUrl, TernaryFilter, TextColumn, TextInputColumn, ToggleColumn,
    DEFAULT_PER_PAGE, DEFAULT_VISIBLE_FILTERS, DRAFT_PREFIX, FILTERS_SEGMENT, FILTER_RESET,
    FILTER_SUBMIT, KEY_COLUMNS, KEY_FILTERS_OPEN, KEY_GROUP, KEY_GROUP_DIRECTION, MAX_PER_PAGE,
    MAX_SEARCH_CHARS, REORDER_SEGMENT, SEARCH_PREFIX,
};
pub use timeline::{Timeline, TimelineItem, TimelineMode, TimelineSide};
pub use tree::{
    conduct, tree_loader, DropPosition, ShowChecked, Tree, TreeCheckState, TreeError, TreeEvent,
    TreeLoader, TreeMove, TreeNode, TreeState, TREE_FIELD_ROOT,
};
pub use value::{cell_text, css_color, is_truthy, truncate};
pub use widgets::{
    render_widget, svg_number, tick_label, Bounds, ChartKind, ChartSeries, ChartWidget, GaugeChart,
    GaugeIndicator, GaugeSweep, Plot, SliceLabels, Stat, StatWidget, Widget, WidgetChrome,
    WidgetStatus, Widgets,
};
pub use widgets::{Highlight, Kbd, Spoiler, StatNumber, StatTrend};

use kxed_livecell::elements::*;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
#[cfg(doctest)]
#[doc = include_str!("../docs/SDUI.md")]
mod sdui_guide_examples {}
