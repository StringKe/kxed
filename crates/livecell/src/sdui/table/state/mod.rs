//! 表格运行时状态：查询、上一次成功的结果快照与加载状态。查询从 URL 重建，页码、排序与筛选因此在浏览器回退与换进程重挂之后仍然成立。

mod drafts;
mod events;
mod expansion;
mod links;
mod pagination;
mod pin;
mod selection;
mod sort;
mod status;

pub use drafts::{DRAFT_PREFIX, FILTERS_SEGMENT, FILTER_RESET, FILTER_SUBMIT, KEY_FILTERS_OPEN};
pub use events::{TableEvent, COLUMN_MOVE};
pub use expansion::{KEY_DETAILS, KEY_EXPANDED, SET_ALL, SET_TOGGLE};
pub use pin::{COLUMN_PIN, PIN_COLUMN_SEGMENT};
pub use selection::RowCheckState;
pub use status::LoadStatus;

use super::query::{SortDirection, TableCapabilities, TableGroup, TableQuery, TableSort};
use super::records::{Record, RecordError, RecordPage, SharedRecordSource};
use super::url::{
    TableUrl, FILTER_PREFIX, KEY_COLUMNS, KEY_DENSITY, KEY_GROUP, KEY_GROUP_DIRECTION, KEY_ORDER,
    SEARCH_PREFIX,
};
use expansion::Expansion;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

/// 表格状态在 field store 里的顶层命名空间。编辑值与表格控件共用一份 store，而 store 合并是顶层键覆盖，表格独占一个顶层键才不会把记录整份冲掉。
pub const TABLE_FIELD_ROOT: &str = "$table";

/// 行选择的 field 键。选中集合是当前页 key 的数组，只活在 field store 里，既不进 URL 也不改变查询，`MAX_PER_PAGE` 因此就是一次能选中的上限。
pub const KEY_SELECTED: &str = "selected";

/// 全选按钮写进选中路径的意图 `{"$page": true}`：TableState 在应用这次更新时才取当时这一页的 key，同一次渲染上先翻页或改筛选再点全选，选中的是新的一页，而不是渲染时写进按钮的那一页。
pub const SELECT_PAGE: &str = "$page";

/// 拖拽重排的 wire 动作段，完整目标形如 `$table.users.$reorder`。
pub const REORDER_SEGMENT: &str = "$reorder";

/// 一张表的完整状态。表名必须是 URL 与 field path 都安全的普通标识符（字母、数字、`_` 与 `-`），它同时是 URL 键前缀与 store 命名空间。
/// `Table` 渲染前克隆一份状态，数据源是共享的 `SharedRecordSource`，克隆只复制当前这一页记录。
#[derive(Clone)]
pub struct TableState {
    url: TableUrl,
    defaults: TableQuery,
    query: TableQuery,
    snapshot: RecordPage,
    status: LoadStatus,
    source: SharedRecordSource,
    path: String,
    location_query: String,
    deselect_on_reload: bool,
    selection_stale: bool,
    /// 全选或勾选意图在应用时解析出的 key；选中路径上的下一次数组更新清掉它。
    selected_page: Option<Vec<String>>,
    /// 最近一次应用到选中路径上的集合，树形勾选意图以它为基准联动父子。
    selection_base: Vec<String>,
    check_strictly: bool,
    expansion: Arc<Expansion>,
    pending_writes: Vec<(String, Value)>,
    drafts: BTreeMap<String, Value>,
    filters_open: bool,
    tab_filters: BTreeMap<String, BTreeMap<String, Value>>,
    default_tab: Option<String>,
    tabs_reset_filters: bool,
}

impl TableState {
    pub fn new(table: impl Into<String>, source: impl Into<SharedRecordSource>) -> Self {
        Self {
            url: TableUrl::new(table),
            defaults: TableQuery::new(),
            query: TableQuery::new(),
            snapshot: RecordPage::default(),
            status: LoadStatus::Idle,
            source: source.into(),
            path: String::new(),
            location_query: String::new(),
            deselect_on_reload: true,
            selection_stale: false,
            selected_page: None,
            selection_base: Vec::new(),
            check_strictly: false,
            expansion: empty_expansion(),
            pending_writes: Vec::new(),
            drafts: BTreeMap::new(),
            filters_open: false,
            tab_filters: BTreeMap::new(),
            default_tab: None,
            tabs_reset_filters: false,
        }
    }

    /// 用一页已经取回的记录建状态，嵌套在展开行里的子表用它：数据在 mount 或 event 里预取，渲染期不取数。
    pub fn preloaded(table: impl Into<String>, page: RecordPage) -> Self {
        let mut state = Self::new(table, super::records::MemoryRecords::new([]));
        state.snapshot = page;
        state.status = LoadStatus::Ready;
        state
    }

    /// 树形勾选时父子互不联动。默认联动：勾选父行带上全部已取回的后代，子行全部勾中时父行随之勾中。
    pub fn check_strictly(mut self) -> Self {
        self.check_strictly = true;
        self
    }

    pub const fn is_check_strictly(&self) -> bool {
        self.check_strictly
    }

    /// 数据源切换可能改变可见范围，既有记录与选中集合不能继续展示或执行动作。
    pub fn set_source(&mut self, source: impl Into<SharedRecordSource>) {
        self.source = source.into();
        self.snapshot = RecordPage::default();
        self.status = LoadStatus::Idle;
        self.selection_stale = true;
        self.forget_details();
    }

    /// 查询的初始值，同时是 URL 与 wire 上筛选值的 JSON 形状来源：两条路径都只有字符串，回解成 bool、数字还是数组由这里的默认值决定。
    pub fn with_defaults(mut self, defaults: TableQuery) -> Self {
        self.query = defaults.clone();
        self.defaults = defaults;
        self
    }

    /// URL 与 wire 能驱动哪些查询维度，通常取自 `Table::capabilities`。必须在 `read_location` 之前调用；不调用时浏览器只能翻页、改每页条数与切换列显隐。
    pub fn declare(mut self, capabilities: TableCapabilities) -> Self {
        self.url = self.url.with_capabilities(capabilities);
        self
    }

    pub const fn capabilities(&self) -> &TableCapabilities {
        self.url.capabilities()
    }

    /// 没有显式排序时用哪一列。必须在 `read_location` 之前调用。
    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let sort = TableSort::new(column, direction);
        self.defaults.set_sort(Some(sort.clone()));
        self.query.set_sort(Some(sort));
        self
    }

    /// 没有显式分组时按哪一列分组。必须在 `read_location` 之前调用。
    pub fn default_group(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let group = TableGroup::new(column, direction);
        self.defaults.set_group(Some(group.clone()));
        self.query.set_group(Some(group));
        self
    }

    /// 保留跨查询的选中集合。默认相反：任何改变结果集的操作都清空选中，否则批量动作会作用到当前结果集里已经不存在的记录上。
    pub fn keep_selection_on_reload(mut self) -> Self {
        self.deselect_on_reload = false;
        self
    }

    pub fn table(&self) -> &str {
        self.url.table()
    }

    pub const fn query(&self) -> &TableQuery {
        &self.query
    }

    pub const fn defaults(&self) -> &TableQuery {
        &self.defaults
    }

    pub fn records(&self) -> &[Record] {
        self.snapshot.records()
    }

    /// 临时取数失败保留快照；永久失败可能表示权限撤销，必须清除已取回的数据。
    pub const fn snapshot(&self) -> &RecordPage {
        &self.snapshot
    }

    pub const fn status(&self) -> &LoadStatus {
        &self.status
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn location_query(&self) -> &str {
        &self.location_query
    }

    /// 选中集合是否已经作废。作废之后渲染与批量动作都按空集合处理，store 里的既有 key 在用户下一次勾选时被整份覆盖。
    pub const fn is_selection_stale(&self) -> bool {
        self.selection_stale
    }

    pub(crate) fn selected_page(&self) -> Option<&[String]> {
        self.selected_page.as_deref()
    }

    /// 主动作废选中集合，产品在自己的批量动作完成之后调用。
    pub fn clear_selection(&mut self) {
        self.selection_stale = true;
    }

    /// 从 URL query string 重建查询。首次 mount、Navigate 与 Remount 都走这条路径，表格状态因此不依赖任何进程内残留。
    pub fn read_query_string(&mut self, query: Option<&str>) {
        self.location_query = query
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        self.query = self.url.decode(&self.location_query, &self.defaults);
        self.selection_stale = false;
        self.drafts.clear();
    }

    /// 同时记住当前路径，分页与排序链接据此拼出完整 href。
    pub fn read_location(&mut self, path: &str, query: Option<&str>) {
        self.path = path.to_string();
        self.read_query_string(query);
    }

    /// 表格控件的 field 路径，例如 `$table.users.page`。排序、页码与筛选都显式写在这里，浏览器的 restore 回放因此带着表格状态一起回来。
    pub fn field_path(&self, key: &str) -> String {
        format!("{}.{}.{}", TABLE_FIELD_ROOT, self.field_segment(), key)
    }

    /// 表名在 field path 里的那一段。纯数字段会被 store 当成数组下标，`$table` 被建成数组后同页其他表的状态全部丢失，因此加 `_` 前缀；URL 键前缀仍用原表名。
    pub(super) fn field_segment(&self) -> String {
        let table = self.table();
        if table.parse::<usize>().is_ok() {
            format!("_{table}")
        } else {
            table.to_string()
        }
    }

    /// 控件的 wire target。`field:` 前缀让一条更新既写进 store，又送到组件 event。
    pub fn field_target(&self, key: &str) -> String {
        format!("field:{}", self.field_path(key))
    }

    pub fn filter_path(&self, name: &str) -> String {
        self.field_path(&format!("{FILTER_PREFIX}{name}"))
    }

    pub fn filter_target(&self, name: &str) -> String {
        format!("field:{}", self.filter_path(name))
    }

    pub fn column_search_path(&self, column: &str) -> String {
        self.field_path(&format!("{SEARCH_PREFIX}{column}"))
    }

    pub fn column_search_target(&self, column: &str) -> String {
        format!("field:{}", self.column_search_path(column))
    }

    pub fn columns_path(&self) -> String {
        self.field_path(KEY_COLUMNS)
    }

    pub fn columns_target(&self) -> String {
        self.field_target(KEY_COLUMNS)
    }

    pub fn order_target(&self) -> String {
        self.field_target(KEY_ORDER)
    }

    pub fn density_target(&self) -> String {
        self.field_target(KEY_DENSITY)
    }

    pub fn group_target(&self) -> String {
        self.field_target(KEY_GROUP)
    }

    pub fn group_direction_target(&self) -> String {
        self.field_target(KEY_GROUP_DIRECTION)
    }

    /// 临时失败保留快照供重试；永久失败不能继续展示数据或保留选择集。
    /// 交给数据源的查询带着能力声明，数据源据此只在声明过的路径上筛选、搜索与排序。页码超出总页数时回到最后一页再取一次。
    pub async fn load(&mut self) {
        self.fetch().await;
        if let Some(last) = self.overflowed_last_page() {
            self.query.set_page(last);
            self.fetch().await;
        }
    }

    async fn fetch(&mut self) {
        let source = self.source.clone();
        let query = self.source_query();
        self.status = LoadStatus::Loading;
        let loaded = source.load(&query).await.and_then(|page| {
            if query.uses_cursor() != page.cursors().is_some() {
                tracing::warn!(target: "kxed::livecell", table = self.table(), reason = "pagination_mode_mismatch", cursor_requested = query.uses_cursor(), "the record source answered with a different pagination mode than the table query asked for; the list shows a contact-your-administrator message");
                return Err(RecordError::builtin_permanent(
                    "sdui-record-error-pagination-mode",
                ));
            }
            Ok(page)
        });
        match loaded {
            Ok(page) => {
                self.snapshot = page;
                self.status = LoadStatus::Ready;
                self.forget_details();
                self.load_expansion().await;
            }
            Err(error) => self.fail(error),
        }
    }

    /// 意图在应用时解析出的结果，由 `handle` 经 `EventCtx::write_field` 写回 store。
    fn write_back(&mut self, path: String, keys: impl IntoIterator<Item = String>) {
        let array = keys.into_iter().map(Value::from).collect();
        self.pending_writes.push((path, Value::Array(array)));
    }

    /// 临时失败保留快照供重试；永久失败（含无权限）清掉记录、展开数据与选中集合。
    fn fail(&mut self, error: RecordError) {
        if !error.is_retryable() {
            self.snapshot = RecordPage::default();
            self.forget_details();
            self.clear_selection();
        }
        self.status = LoadStatus::Failed(error);
    }

    fn forget_details(&mut self) {
        if !self.expansion.is_details_empty() {
            Arc::make_mut(&mut self.expansion).forget_details();
        }
    }
}

fn empty_expansion() -> Arc<Expansion> {
    static EMPTY: OnceLock<Arc<Expansion>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::new(Expansion::default())))
}
