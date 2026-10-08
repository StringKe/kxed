//! kxed Server-Driven UI framework 的 schema 层：`Schema` 声明契约、字段、布局、动作与
//! `ElementKind` 主题槽位。runtime 层 `kxed-livecell` 在这里整体 re-export，只依赖本 crate
//! 即可写完整页面。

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
pub mod widget;

#[cfg(test)]
mod csp_subset;
#[cfg(test)]
mod product_tests;

pub use kxed_livecell::*;

pub use account::{
    search_loader, AccountForm, AccountInput, AccountPage, GlobalSearch, GlobalSearchError,
    GlobalSearchSource, GlobalSearchState, SearchEvent, SearchFuture, SearchLoader, SearchQuery,
    SearchResult, SearchStatus, SimplePage, TenantChoice, TenantSwitcher, UserMenu,
};
pub use action_bar::{ActionBar, ActionBarPosition, ActionBarTexts};
pub use actions::{
    modal_field, modal_scope, Action, ActionChrome, ActionGroup, ActionGroupAlignment, Button,
    CreateAction, DeleteAction, EditAction, Link, Modal, ReplicateAction, ViewAction,
    MODAL_FIELD_ROOT,
};
pub use anchor::{Anchor, AnchorDirection, AnchorLink, AnchorVariant};
pub use card::{Card, CardSection};
pub use display::{
    format_number, Badge, BadgeVariant, Code, Divider, DividerLabelPosition, DividerOrientation,
    Indicator, IndicatorPosition, NumberFormatter, Tag,
};
pub use feedback::{
    Alert, AlertKind, EmptyState, LoadingOverlay, Progress, ProgressKind, ProgressStatus,
    ResultStatus, ResultView, RingProgress, RingSection, SemiCircleLabelPosition,
    SemiCircleOrientation, SemiCircleProgress, Skeleton, SkeletonBlock, Spin, StatusView,
    ViewState,
};
pub use fields::{
    AutoComplete, AutoCompleteOption, Cascader, CascaderOption, MaskInput, MentionOption,
    MentionQuery, Mentions, PinInput, PinInputType, Transfer, TransferItem,
};
pub use fields::{
    Builder, BuilderBlock, BuilderType, Checkbox, CheckboxList, CheckboxOption, CodeEditor,
    CodeLanguage, ColorPicker, DatePicker, DateTimePicker, FilePanelLayout, FileUpload,
    GridDirection, Hidden, KeyValue, KeyValueEntry, MarkdownButton, MarkdownEditor, NumberInput,
    Placeholder, Radio, RadioOption, Repeater, RepeaterColumn, RepeaterItem, RichText,
    RichTextTool, RichTextToolGroup, Select, SelectOption, Slider, TagsInput, TextInput, Textarea,
    TimePicker, Toggle, ToggleButtonOption, ToggleButtons, TreeSelect,
};
pub use fields::{CalendarLevel, DateRange, RangePicker};
pub use fields::{Chip, ChipGroup, ChipOption, Rating, SegmentedControl, SegmentedOption};
pub use infolist::DescriptionsLayout;
pub use infolist::{
    BooleanEntry, CodeEntry, ColorEntry, Entry, EntryAlign, EntryDefault, EntrySize, EntryWeight,
    IconEntry, ImageEntry, Infolist, InfolistEntry, KeyValuesEntry, ListEntry, PreparedEntry,
    RepeatableEntry, Split, TextEntry, UrlEntry,
};
pub use json_view::{render_json, JsonColumn, JsonEntry, JsonView};
pub use layouts::{
    tab_url_key, Fieldset, FusedGroup, Grid, GridColumns, Group, Section, Step, Tab, Tabs, Wizard,
    SECTION_FIELD_ROOT, TAB_KEY,
};
pub use layouts::{
    Collapse, CollapseChange, CollapsePanel, StepStatus, StepsVariant, TabPlacement, TabsType,
    COLLAPSE_FIELD_ROOT,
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
    drawer_field, Affix, AffixPosition, Drawer, DrawerPlacement, DrawerSize, DrawerToggle,
    HoverCard, OverlayPlacement, Popconfirm, Popover, Tooltip, DRAWER_FIELD_ROOT,
};
pub use pagination::{
    page_items, PageItem, Pagination, PaginationEvent, PaginationState, PaginationTexts,
    PAGINATION_FIELD_ROOT,
};
pub use panel::{
    navigation_access, navigation_badge_html, navigation_badge_target, AllowAllNavigation, Brand,
    Breadcrumb, BreadcrumbItem, ContentWidth, Navigation, NavigationAccess, NavigationAccessFn,
    NavigationAccessFuture, NavigationActive, NavigationBadge, NavigationBatchFuture,
    NavigationGroup, NavigationItem, NavigationVisibility, PanelLayout, ResolvedGroup,
    ResolvedItem, ResolvedNavigation, SubNavigation, ThemeSwitch, DEFAULT_NAVIGATION_LABEL,
    NAVIGATION_CONCURRENCY,
};
pub use render::SchemaRender;
pub use resource::{page_message, render_form, Dashboard, FormState, ResourcePage};
pub use sanitize::sanitize_html;
pub use schema::dehydrate::Value;
pub use schema::{
    AsField, Closure, ClosureCtx, Color, ColumnSpan, Dehydrate, Dehydrator, ElementKind, Field,
    FieldChrome, FieldSlots, IconPosition, IntoClosure, IntoSchema, LiveBinding, PreparedField,
    Rule, Schema, SchemaComponent, SchemaNode, SchemaSource, Size, StateAttributes, StateAttrs,
    StateTrigger, TextTransform, ThemeMode, Validator, Variant,
};
pub use table::{
    column_style, filter_layout_style, record_loader, selected_keys, BadgeColumn, CheckboxColumn,
    ColorColumn, Column, ColumnAlign, ColumnEdit, ColumnFixed, ColumnOption, CustomFilter,
    DateColumn, DateRangeFilter, FilterOption, FilterState, FilterTexts, FiltersLayout, IconColumn,
    ImageColumn, LightFilter, LoadStatus, MemoryRecords, NumberColumn, PageCursors, PreparedColumn,
    PreparedFilter, ProgressColumn, QueryFilter, RatingColumn, Record, RecordError, RecordFuture,
    RecordGroup, RecordLink, RecordLoader, RecordPage, RecordSource, SelectColumn, SelectFilter,
    SortDirection, Table, TableCapabilities, TableColumn, TableDensity, TableEdit, TableEvent,
    TableFilter, TableGroup, TablePagination, TableQuery, TableReorder, TableSort, TableState,
    TableUrl, TernaryFilter, TextColumn, TextInputColumn, ToggleColumn, DEFAULT_PER_PAGE,
    DEFAULT_VISIBLE_FILTERS, DRAFT_PREFIX, FILTERS_SEGMENT, FILTER_RESET, FILTER_SUBMIT,
    KEY_COLUMNS, KEY_FILTERS_OPEN, KEY_GROUP, KEY_GROUP_DIRECTION, MAX_PER_PAGE, MAX_SEARCH_CHARS,
    REORDER_SEGMENT, SEARCH_PREFIX,
};
pub use timeline::{Timeline, TimelineItem, TimelineMode, TimelineSide};
pub use tree::{
    conduct, tree_loader, DropPosition, ShowChecked, Tree, TreeCheckState, TreeError, TreeEvent,
    TreeFuture, TreeLoader, TreeMove, TreeNode, TreeState, TREE_FIELD_ROOT,
};
pub use value::{cell_text, css_color, truncate, truthy};
pub use widget::{
    render_widget, svg_number, tick_label, Bounds, ChartKind, ChartSeries, ChartWidget, GaugeChart,
    GaugeIndicator, GaugeSweep, Plot, SliceLabels, Stat, StatWidget, Widget, WidgetChrome, Widgets,
};
pub use widget::{Highlight, Kbd, Spoiler, StatTrend};

use kxed_livecell::elements::*;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
#[cfg(doctest)]
#[doc = include_str!("../../../../docs/SDUI.md")]
mod sdui_guide_examples {}
