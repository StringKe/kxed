//! 表格运行时状态：查询、上一次成功的结果快照与加载状态。查询从 URL 重建，
//! 页码、排序与筛选因此在浏览器回退与换进程重挂之后仍然成立。

use super::query::{SortDirection, TableQuery, TableSort, DEFAULT_PER_PAGE};
use super::records::{Record, RecordError, RecordPage, RecordSource};
use super::url::{
    TableUrl, FILTER_PREFIX, KEY_DIRECTION, KEY_PAGE, KEY_PER_PAGE, KEY_SEARCH, KEY_SORT,
};
use crate::{ComponentEvent, ComponentOperation};
use serde_json::Value;
use std::sync::Arc;

/// 表格状态在 field store 里的顶层命名空间。编辑值与表格控件共用一份 store，
/// 而 store 合并是顶层键覆盖，表格独占一个顶层键才不会把记录整份冲掉。
pub const TABLE_FIELD_ROOT: &str = "$table";

/// 行选择的 field 键。选中集合是当前页 key 的数组，只活在 field store 里，
/// 既不进 URL 也不改变查询，`MAX_PER_PAGE` 因此就是一次能选中的上限。
pub const KEY_SELECTED: &str = "selected";

/// 一条事件对这张表的意义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableEvent {
    /// 目标不属于本表，调用方必须原样放行给其他组件。
    Ignored,
    /// 已应用，但查询没变，不需要重新取数。
    Unchanged,
    /// 查询变了，需要重新取数。
    Reload,
}

/// 取数状态。失败时上一页记录仍在，表格显示旧数据加错误条，而不是一张空表。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LoadStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed(RecordError),
}

impl LoadStatus {
    pub const fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub const fn is_failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }

    pub const fn error(&self) -> Option<&RecordError> {
        match self {
            Self::Failed(error) => Some(error),
            _ => None,
        }
    }
}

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
        }
    }

    /// 查询的初始值，同时是 URL 里筛选值的 JSON 形状来源：URL 只有字符串，
    /// 回解成 bool、数字还是数组由这里的默认值决定。
    pub fn with_defaults(mut self, defaults: TableQuery) -> Self {
        self.query = defaults.clone();
        self.defaults = defaults;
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

    /// 上一次成功取数的结果。取数失败时它保持不变，表格继续显示旧数据。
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

    /// 从 URL query string 重建查询。首次 mount、Navigate 与 Remount 都走这条路径，
    /// 表格状态因此不依赖任何进程内残留。
    pub fn from_query_string(&mut self, query: Option<&str>) {
        self.location_query = query
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        self.query = self.url.decode(&self.location_query, &self.defaults);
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

    /// 表格控件的 field 路径，例如 `$table.users.page`。排序、页码与筛选都显式
    /// 写在这里，浏览器的 restore 回放因此带着表格状态一起回来。
    pub fn field_path(&self, key: &str) -> String {
        format!("{}.{}.{}", TABLE_FIELD_ROOT, self.table(), key)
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

    /// 应用一条事件。表名不完全相同一律 Ignored：一页多表时，`users` 的翻页
    /// 绝不能落到 `users_archive` 上。
    pub fn apply_event(&mut self, event: &ComponentEvent) -> TableEvent {
        let ComponentOperation::Update { value } = &event.operation else {
            return TableEvent::Ignored;
        };
        let Some(key) = self.event_key(&event.target) else {
            return TableEvent::Ignored;
        };
        let before = self.query.clone();
        if !self.apply_key(key, value) {
            return TableEvent::Ignored;
        }
        if self.query == before {
            TableEvent::Unchanged
        } else {
            TableEvent::Reload
        }
    }

    /// 应用事件，需要时顺带取数。组件的 `event` 直接把事件转发到这里即可。
    pub async fn handle_event(&mut self, event: &ComponentEvent) -> TableEvent {
        let outcome = self.apply_event(event);
        if outcome == TableEvent::Reload {
            self.load().await;
        }
        outcome
    }

    /// 取数。失败保留上一页记录并进入失败态，因为清空会让用户以为数据真的没了。
    pub async fn load(&mut self) {
        let source = Arc::clone(&self.source);
        let query = self.query.clone();
        self.status = LoadStatus::Loading;
        match source.load(&query).await {
            Ok(page) => {
                self.snapshot = page;
                self.status = LoadStatus::Ready;
            }
            Err(error) => self.status = LoadStatus::Failed(error),
        }
    }

    pub fn total_pages(&self) -> Option<u32> {
        self.snapshot.page_count(self.query.per_page())
    }

    pub fn has_previous_page(&self) -> bool {
        self.query.page() > 1
    }

    pub fn has_next_page(&self) -> bool {
        match self.total_pages() {
            Some(total) => self.query.page() < total,
            None => self.snapshot.has_more(),
        }
    }

    fn event_key<'a>(&self, target: &'a str) -> Option<&'a str> {
        let rest = target
            .strip_prefix("field:")?
            .strip_prefix(TABLE_FIELD_ROOT)?
            .strip_prefix('.')?;
        let (table, key) = rest.split_once('.')?;
        (table == self.table() && !key.is_empty()).then_some(key)
    }

    fn apply_key(&mut self, key: &str, value: &Value) -> bool {
        if let Some(name) = key.strip_prefix(FILTER_PREFIX) {
            self.query.set_filter(name, value.clone());
            return true;
        }
        match key {
            KEY_PAGE => self.query.set_page(unsigned(value).unwrap_or(1)),
            KEY_PER_PAGE => self
                .query
                .set_per_page(unsigned(value).unwrap_or(DEFAULT_PER_PAGE)),
            KEY_SEARCH => self.query.set_search(text(value)),
            KEY_SORT => self.apply_sort(value),
            KEY_DIRECTION => self.apply_direction(value),
            KEY_SELECTED => {}
            _ => return false,
        }
        true
    }

    /// 列头只回传列名，三态循环在服务端算：浏览器不持有排序状态。
    fn apply_sort(&mut self, value: &Value) {
        let column = text(value);
        if column.is_empty() {
            self.query.set_sort(None);
        } else {
            self.query.toggle_sort(&column);
        }
    }

    fn apply_direction(&mut self, value: &Value) {
        let Some(column) = self.query.sort().map(|sort| sort.column().to_string()) else {
            return;
        };
        let Some(direction) = SortDirection::parse(&text(value)) else {
            return;
        };
        self.query.set_sort(Some(TableSort::new(column, direction)));
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn unsigned(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
    .map(|number| number.min(u64::from(u32::MAX)) as u32)
}
