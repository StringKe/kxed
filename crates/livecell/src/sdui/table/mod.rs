//! 表格：查询状态、URL 往返、数据源、筛选器、列与渲染。可分享、可回退、可粘贴的状态进 URL，一次性状态留在 server component，表格因此在换进程重挂后仍停在同一页。

pub mod column;
mod component;
pub mod filter;
mod inline;
pub mod query;
pub mod records;
mod render;
pub mod state;
pub mod summary;
pub mod tab;
#[cfg(test)]
mod tests;
pub mod url;
pub mod wire;

#[cfg(feature = "fly")]
pub(crate) use column::ExportText;
pub use column::{
    ActionSelectColumn, ActionToggleColumn, BadgeColumn, BooleanColumn, BoundRowAction,
    CheckboxColumn, ColorColumn, Column, ColumnAlign, ColumnEdit, ColumnFixed, ColumnGroup,
    ColumnOption, DateColumn, EDIT_SEGMENT, IconColumn, ImageColumn, MoneyColumn, MultiMoneyColumn,
    NumberColumn, NumberInputColumn, PreparedColumn, ProgressColumn, RatingColumn, RecordLink,
    RowActionBindings, SelectColumn, TableColumn, TagListColumn, TextColumn, TextInputColumn,
    ToggleColumn, cell_text, column_style, escape_segment, unescape_segment,
};
#[cfg(feature = "fly")]
pub(crate) use component::filter_options::{FilterOptionsCtx, is_filter_options_event};
pub use component::{ExpandRender, ExpandedRow, Table};
pub use filter::{
    AdvancedSearch, AdvancedSearchPanel, AdvancedSearchPresentation, BarFilter, BatchTextFilter,
    CompositeFilter, CustomFilter, DEFAULT_VISIBLE_FILTERS, DateFilter, DateRangeBounds,
    DateRangeFilter, DateRangePreset, FilterBar, FilterOption, FilterSection, FilterState,
    FilterTexts, FilterTier, FiltersLayout, LightFilter, NumberRangeFilter, PreparedFilter,
    QueryFilter, SearchTab, SearchTabs, SelectFilter, TableFilter, TernaryFilter, TextFilter,
    TextFilterMatch, filter_advanced_style, filter_layout_style, next_day_ymd, today_in_offset,
};
pub use query::{
    BatchKey, DEFAULT_PER_PAGE, DateRangeKey, FilterKey, FilterKeySet, FilterValueError,
    FilterValueErrorKind, MAX_PER_PAGE, MAX_SEARCH_CHARS, NumberRange, NumberRangeKey,
    PaginationMode, SortDirection, TableCapabilities, TableDensity, TableGroup, TablePagination,
    TableQuery, TableSort, UtcDateRange, parse_batch_items,
};
pub use records::{
    MemoryRecords, PageCursors, ProcedureRecords, ProcedureRecordsExt, Record, RecordError,
    RecordGroup, RecordLoader, RecordPage, RecordSource, SharedRecordSource, list_input,
    record_failure, record_loader, record_page, tree_records,
};
pub use state::{
    COLUMN_MOVE, COLUMN_PIN, COMPOSITE_PREFIX, DRAFT_PREFIX, DRAFT_SEARCH, FILTER_RESET,
    FILTER_SUBMIT, FILTERS_SEGMENT, KEY_DETAILS, KEY_EXPANDED, KEY_FILTERS_OPEN, KEY_SELECTED,
    LoadStatus, PIN_COLUMN_SEGMENT, REORDER_SEGMENT, RowCheckState, SELECT_PAGE, SET_ALL,
    SET_TOGGLE, TABLE_FIELD_ROOT, TableEvent, TableState,
};
pub use summary::{SummaryCell, SummaryCompute, SummaryRow};
pub use tab::{FilterTabs, TableTab};
pub use url::{
    FILTER_PREFIX, KEY_COLUMNS, KEY_DENSITY, KEY_DIRECTION, KEY_FILTER_REF, KEY_GROUP,
    KEY_GROUP_DIRECTION, KEY_ORDER, KEY_PAGE, KEY_PER_PAGE, KEY_PIN, KEY_SEARCH, KEY_SORT, KEY_TAB,
    MAX_URL_FILTER_VALUE_BYTES, SEARCH_PREFIX, TableUrl, viewer_scope,
};
pub use wire::{TableEdit, TableReorder, selected_keys};
