//! 表格运行时状态：查询、上一次成功的结果快照与加载状态。查询从 URL 重建，
//! 页码、排序与筛选因此在浏览器回退与换进程重挂之后仍然成立。

mod events;
mod pagination;
mod status;

pub use events::TableEvent;
pub use status::LoadStatus;

use super::query::{SortDirection, TableCapabilities, TableGroup, TableQuery, TableSort};
use super::records::{Record, RecordError, RecordPage, RecordSource};
use super::url::{
    TableUrl, FILTER_PREFIX, KEY_COLUMNS, KEY_GROUP, KEY_GROUP_DIRECTION, SEARCH_PREFIX,
};
use std::sync::Arc;

/// 表格状态在 field store 里的顶层命名空间。编辑值与表格控件共用一份 store，
/// 而 store 合并是顶层键覆盖，表格独占一个顶层键才不会把记录整份冲掉。
pub const TABLE_FIELD_ROOT: &str = "$table";

/// 行选择的 field 键。选中集合是当前页 key 的数组，只活在 field store 里，
/// 既不进 URL 也不改变查询，`MAX_PER_PAGE` 因此就是一次能选中的上限。
pub const KEY_SELECTED: &str = "selected";

/// 全选按钮写进选中路径的意图 `{"$page": true}`：TableState 在应用这次更新时才取当时这一页的 key，
/// 同一次渲染上先翻页或改筛选再点全选，选中的是新的一页，而不是渲染时写进按钮的那一页。
pub const SELECT_PAGE: &str = "$page";

/// 拖拽重排的 wire 动作段，完整目标形如 `$table.users.$reorder`。
pub const REORDER_SEGMENT: &str = "$reorder";

/// 一张表的完整状态。表名必须是 URL 与 field path 都安全的普通标识符（字母、数字、
/// `_` 与 `-`），它同时是 URL 键前缀与 store 命名空间。`Table` 渲染前克隆一份状态，
/// 数据源是 `Arc`，克隆只复制当前这一页记录。
#[derive(Clone)]
pub struct TableState {
    url: TableUrl,
    defaults: TableQuery,
    query: TableQuery,
    snapshot: RecordPage,
    status: LoadStatus,
    source: Arc<dyn RecordSource>,
    path: String,
    location_query: String,
    deselect_on_reload: bool,
    selection_stale: bool,
    /// 全选意图在应用时解析出的 key；选中路径上的下一次更新清掉它。
    selected_page: Option<Vec<String>>,
}

impl TableState {
    pub fn new(table: impl Into<String>, source: Arc<dyn RecordSource>) -> Self {
        Self {
            url: TableUrl::new(table),
            defaults: TableQuery::new(),
            query: TableQuery::new(),
            snapshot: RecordPage::default(),
            status: LoadStatus::Idle,
            source,
            path: String::new(),
            location_query: String::new(),
            deselect_on_reload: true,
            selection_stale: false,
            selected_page: None,
        }
    }

    /// 数据源切换可能改变可见范围，旧记录与选中集合不能继续展示或执行动作。
    pub fn set_source(&mut self, source: Arc<dyn RecordSource>) {
        self.source = source;
        self.snapshot = RecordPage::default();
        self.status = LoadStatus::Idle;
        self.selection_stale = true;
    }

    /// 查询的初始值，同时是 URL 与 wire 上筛选值的 JSON 形状来源：两条路径都只有字符串，
    /// 回解成 bool、数字还是数组由这里的默认值决定。
    pub fn with_defaults(mut self, defaults: TableQuery) -> Self {
        self.query = defaults.clone();
        self.defaults = defaults;
        self
    }

    /// URL 与 wire 能驱动哪些查询维度，通常取自 `Table::capabilities`。必须在 `from_location`
    /// 之前调用；不调用时浏览器只能翻页、改每页条数与切换列显隐。
    pub fn declare(mut self, capabilities: TableCapabilities) -> Self {
        self.url = self.url.with_capabilities(capabilities);
        self
    }

    pub const fn capabilities(&self) -> &TableCapabilities {
        self.url.capabilities()
    }

    /// 没有显式排序时用哪一列。必须在 `from_location` 之前调用。
    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let sort = TableSort::new(column, direction);
        self.defaults.set_sort(Some(sort.clone()));
        self.query.set_sort(Some(sort));
        self
    }

    /// 没有显式分组时按哪一列分组。必须在 `from_location` 之前调用。
    pub fn default_group(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let group = TableGroup::new(column, direction);
        self.defaults.set_group(Some(group.clone()));
        self.query.set_group(Some(group));
        self
    }

    /// 保留跨查询的选中集合。默认相反：任何改变结果集的操作都清空选中，
    /// 否则批量动作会作用到当前结果集里已经不存在的记录上。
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

    /// 临时取数失败保留快照；永久失败可能表示权限撤销，必须清除旧数据。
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

    /// 选中集合是否已经作废。作废之后渲染与批量动作都按空集合处理，
    /// store 里的旧 key 在用户下一次勾选时被整份覆盖。
    pub const fn selection_is_stale(&self) -> bool {
        self.selection_stale
    }

    pub(crate) fn selected_page(&self) -> Option<&[String]> {
        self.selected_page.as_deref()
    }

    /// 主动作废选中集合，产品在自己的批量动作完成之后调用。
    pub fn clear_selection(&mut self) {
        self.selection_stale = true;
    }

    /// 从 URL query string 重建查询。首次 mount、Navigate 与 Remount 都走这条路径，
    /// 表格状态因此不依赖任何进程内残留。
    pub fn from_query_string(&mut self, query: Option<&str>) {
        self.location_query = query
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        self.query = self.url.decode(&self.location_query, &self.defaults);
        self.selection_stale = false;
    }

    /// 同时记住当前路径，分页与排序链接据此拼出完整 href。
    pub fn from_location(&mut self, path: &str, query: Option<&str>) {
        self.path = path.to_string();
        self.from_query_string(query);
    }

    /// 把一个查询写成本页地址。其他表与未知键原样保留，浏览器 Navigate 回来后
    /// `from_query_string` 能重建出同一个查询。
    pub fn url_for(&self, query: &TableQuery) -> String {
        let encoded = self.url.encode(&self.location_query, query, &self.defaults);
        if encoded.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, encoded)
        }
    }

    pub fn page_url(&self, page: u32) -> String {
        let mut query = self.query.clone();
        query.set_page(page);
        self.url_for(&query)
    }

    /// 列头链接：点一次走一格升序 -> 降序 -> 清除。
    pub fn sort_url(&self, column: &str) -> String {
        let mut query = self.query.clone();
        query.toggle_sort(column);
        self.url_for(&query)
    }

    /// 清掉这几维筛选之后的地址。指示条上的每一颗都是一个可分享、可回退的链接，
    /// 浏览器回退因此能把刚清掉的筛选原样带回来。
    pub fn clear_filters_url<S: AsRef<str>>(&self, names: &[S]) -> String {
        let mut query = self.query.clone();
        for name in names {
            query.clear_filter(name.as_ref());
        }
        self.url_for(&query)
    }

    /// 清掉全部筛选、全局搜索与单列搜索之后的地址。
    pub fn clear_all_filters_url(&self) -> String {
        let mut query = self.query.clone();
        query.clear_filters();
        query.set_search("");
        for column in self
            .query
            .column_searches()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
        {
            query.set_column_search(column, "");
        }
        self.url_for(&query)
    }

    /// 切换分组列的链接。传入当前分组列等于取消分组。
    pub fn group_url(&self, column: &str) -> String {
        let mut query = self.query.clone();
        let same = query.group().is_some_and(|group| group.column() == column);
        let next = (!same && !column.is_empty())
            .then(|| TableGroup::new(column, SortDirection::Ascending));
        query.set_group(next);
        self.url_for(&query)
    }

    /// 表格控件的 field 路径，例如 `$table.users.page`。排序、页码与筛选都显式
    /// 写在这里，浏览器的 restore 回放因此带着表格状态一起回来。
    pub fn field_path(&self, key: &str) -> String {
        format!("{}.{}.{}", TABLE_FIELD_ROOT, self.field_segment(), key)
    }

    /// 表名在 field path 里的那一段。纯数字段会被 store 当成数组下标，`$table` 被建成数组后
    /// 同页其他表的状态全部丢失，因此加 `_` 前缀；URL 键前缀仍用原表名。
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

    pub fn group_target(&self) -> String {
        self.field_target(KEY_GROUP)
    }

    pub fn group_direction_target(&self) -> String {
        self.field_target(KEY_GROUP_DIRECTION)
    }

    /// 临时失败保留快照供重试；永久失败不能继续展示数据或恢复旧选择集。交给数据源的查询
    /// 带着能力声明，数据源据此只在声明过的路径上筛选、搜索与排序。
    pub async fn load(&mut self) {
        let source = Arc::clone(&self.source);
        let capabilities = self.capabilities().including(&self.defaults);
        let query = self.query.clone().with_capabilities(capabilities);
        self.status = LoadStatus::Loading;
        let loaded = source.load(&query).await.and_then(|page| {
            if query.uses_cursor() != page.cursors().is_some() {
                return Err(RecordError::permanent(
                    "Data source returned a different pagination mode",
                ));
            }
            Ok(page)
        });
        match loaded {
            Ok(page) => {
                self.snapshot = page;
                self.status = LoadStatus::Ready;
            }
            Err(error) => {
                if !error.is_retryable() {
                    self.snapshot = RecordPage::default();
                    self.clear_selection();
                }
                self.status = LoadStatus::Failed(error);
            }
        }
    }
}
