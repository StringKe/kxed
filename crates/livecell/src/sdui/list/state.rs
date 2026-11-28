//! List 的运行时状态：查询、已取回的记录、加载状态与访问裁决。查询与「加载更多」的进度都在 URL 里，首次 mount、Navigate 与 Remount 走同一条 `read_location` 加 `load`，列表因此不依赖进程内残留。
//! 取数复用表格的 `RecordSource`、`TableQuery` 与 URL 编码，同一个数据源可以同时喂表格与列表。

use crate::sdui::layouts::{query, token};
use crate::sdui::table::{
    LoadStatus, PageCursors, Record, RecordError, RecordPage, SharedRecordSource,
    TableCapabilities, TableQuery, TableUrl,
};
use crate::sdui::EventCtx;
use serde_json::Value;
use std::collections::BTreeSet;

/// 列表状态在 field store 里的顶层命名空间，与 `$table` 分开，同名的表格与列表互不干扰。
pub const LIST_FIELD_ROOT: &str = "$list";

/// 「加载更多」进度的 URL 键后缀，完整键形如 `feed_more`，取值是已经加载到的最后一页。
pub const KEY_MORE: &str = "more";

/// 一次渲染最多连续加载的页数。超过之后「加载更多」换成跳到下一页，单页体积因此有上界。
pub const MAX_MORE_PAGES: u32 = 10;

/// 翻页形态：页码链接，或在当前页后面追加下一页的「加载更多」。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListPaging {
    #[default]
    Pages,
    LoadMore,
}

#[derive(Clone)]
pub struct ListState {
    pub(super) name: String,
    pub(super) url: TableUrl,
    pub(super) defaults: TableQuery,
    pub(super) query: TableQuery,
    pub(super) paging: ListPaging,
    pub(super) through: u32,
    pub(super) records: Vec<Record>,
    pub(super) total: Option<u64>,
    pub(super) has_more: bool,
    pub(super) cursors: Option<PageCursors>,
    pub(super) status: LoadStatus,
    pub(super) forbidden: Option<String>,
    pub(super) source: SharedRecordSource,
    pub(super) path: String,
    pub(super) location_query: String,
}

impl ListState {
    /// 列表名同时是 URL 键前缀与 store 命名空间，规整成只含字母、数字、`-` 与 `_` 的标识符；以数字开头时补 `_`，否则 store 会把 `$list` 建成数组。
    pub fn new(name: impl Into<String>, source: impl Into<SharedRecordSource>) -> Self {
        let mut name = token(&name.into(), "list");
        if name.starts_with(|character: char| character.is_ascii_digit()) {
            name.insert(0, '_');
        }
        Self {
            url: TableUrl::new(name.clone()),
            name,
            defaults: TableQuery::new(),
            query: TableQuery::new(),
            paging: ListPaging::Pages,
            through: 1,
            records: Vec::new(),
            total: None,
            has_more: false,
            cursors: None,
            status: LoadStatus::Idle,
            forbidden: None,
            source: source.into(),
            path: String::new(),
            location_query: String::new(),
        }
    }

    pub fn with_defaults(mut self, defaults: TableQuery) -> Self {
        self.query = defaults.clone();
        self.defaults = defaults;
        self
    }

    /// URL 能驱动哪些搜索、排序与筛选维度，规则与 `TableState::declare` 相同。
    pub fn declare(mut self, capabilities: TableCapabilities) -> Self {
        self.url = self.url.with_capabilities(capabilities);
        self
    }

    /// 用「加载更多」代替页码。只对页码分页生效，游标分页仍按上一页与下一页翻。
    pub fn load_more(mut self) -> Self {
        self.paging = ListPaging::LoadMore;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn paging(&self) -> ListPaging {
        self.paging
    }

    pub const fn query(&self) -> &TableQuery {
        &self.query
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    pub const fn status(&self) -> &LoadStatus {
        &self.status
    }

    pub const fn total(&self) -> Option<u64> {
        self.total
    }

    /// 访问被拒绝时的说明。它与取数失败是两种状态：拒绝不提供重试，也不调用数据源。
    pub fn forbidden(&self) -> Option<&str> {
        self.forbidden.as_deref()
    }

    /// 产品在 mount 或 event 里完成授权裁决后调用。拒绝会清空已取回的记录。
    pub fn forbid(&mut self, message: impl Into<String>) {
        self.forbidden = Some(message.into());
        self.clear_records();
        self.status = LoadStatus::Idle;
    }

    pub fn allow(&mut self) {
        self.forbidden = None;
    }

    /// 从地址重建查询与加载进度。「加载更多」的进度夹在当前页之后的 `MAX_MORE_PAGES` 页以内。
    pub fn read_location(&mut self, path: &str, location: Option<&str>) {
        self.path = path.to_string();
        self.location_query = location
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        self.query = self.url.decode(&self.location_query, &self.defaults);
        let first = self.query.page();
        let last = first.saturating_add(MAX_MORE_PAGES - 1);
        self.through = query::value(&self.location_query, &self.more_key())
            .and_then(|raw| raw.parse::<u32>().ok())
            .map_or(first, |through| through.clamp(first, last));
    }

    /// 取数。被拒绝时不调用数据源；临时失败保留上一次成功的记录供重试，永久失败清空记录。页码超出总页数时回到最后一页再取一次，与 `TableState::load` 一致。
    pub async fn load(&mut self) {
        self.fetch().await;
        if let Some(last) = self.overflowed_last_page() {
            self.query.set_page(last);
            self.through = last;
            self.fetch().await;
        }
    }

    fn overflowed_last_page(&self) -> Option<u32> {
        if !matches!(self.status, LoadStatus::Ready) {
            return None;
        }
        self.total_pages().filter(|&last| self.query.page() > last)
    }

    async fn fetch(&mut self) {
        if self.forbidden.is_some() {
            return;
        }
        let source = self.source.clone();
        let capabilities = self.url.capabilities().including(&self.defaults);
        let base = self.query.clone().with_capabilities(capabilities);
        let pages = if base.uses_cursor() || self.paging == ListPaging::Pages {
            1
        } else {
            self.through.saturating_sub(self.query.page()) + 1
        };
        self.status = LoadStatus::Loading;
        let mut records = Vec::new();
        let mut last = RecordPage::default();
        let mut reached = self.query.page();
        for offset in 0..pages {
            let mut query = base.clone();
            if !query.uses_cursor() {
                query.set_page(self.query.page() + offset);
            }
            let page = match source.load(&query).await {
                Ok(page) if query.uses_cursor() != page.cursors().is_some() => {
                    tracing::warn!(target: "kxed::livecell", list = self.name(), reason = "pagination_mode_mismatch", cursor_requested = query.uses_cursor(), "the record source answered with a different pagination mode than the list query asked for; the list shows a contact-your-administrator message");
                    Err(RecordError::builtin_permanent(
                        "sdui-record-error-pagination-mode",
                    ))
                }
                other => other,
            };
            let page = match page {
                Ok(page) => page,
                Err(error) => return self.fail(error),
            };
            records.extend(page.records().iter().cloned());
            reached = query.page();
            let more = page_has_more(&page, &query);
            last = page;
            if !more {
                break;
            }
        }
        self.records = records;
        self.total = last.total();
        self.has_more = page_has_more(&last, &self.query_at(reached));
        self.cursors = last.cursors().cloned();
        self.through = reached;
        self.status = LoadStatus::Ready;
    }

    fn fail(&mut self, error: RecordError) {
        if !error.is_retryable() {
            self.clear_records();
        }
        self.status = LoadStatus::Failed(error);
    }

    fn clear_records(&mut self) {
        self.records.clear();
        self.total = None;
        self.has_more = false;
        self.cursors = None;
    }

    pub fn selected_path(&self) -> String {
        format!("{LIST_FIELD_ROOT}.{}.selected", self.name)
    }

    pub fn selected_target(&self) -> String {
        format!("field:{}", self.selected_path())
    }

    /// 渲染期的选中集合：只保留已取回记录里存在的 key，去重后按记录顺序排列。
    pub fn selected(&self, ctx: &crate::sdui::ClosureCtx<'_>) -> Vec<String> {
        self.filter_selection(ctx.get(&self.selected_path()))
    }

    /// 事件处理时的选中集合，批量动作按它执行而不是按按钮参数里的 key：记录此刻不在本列表里的 key（别页、别的租户或浏览器伪造的）一律丢弃。
    pub fn selection(&self, field_store: &Value) -> Vec<String> {
        self.filter_selection(crate::sdui::store::get_path(
            field_store,
            &self.selected_path(),
        ))
    }

    /// 批量动作完成后清空选中集合。
    pub fn clear_selection(&self, ctx: &mut EventCtx<'_>) {
        ctx.write_field(self.selected_path(), Value::Array(Vec::new()));
    }

    fn filter_selection(&self, stored: Option<&Value>) -> Vec<String> {
        let stored: BTreeSet<String> = match stored {
            Some(Value::Array(items)) => items.iter().filter_map(key_text).collect(),
            Some(value) => key_text(value).into_iter().collect(),
            None => BTreeSet::new(),
        };
        let mut seen = BTreeSet::new();
        self.records
            .iter()
            .map(Record::key)
            .filter(|key| stored.contains(*key) && seen.insert(*key))
            .map(str::to_string)
            .collect()
    }
}

pub(super) fn page_has_more(page: &RecordPage, query: &TableQuery) -> bool {
    match page.total() {
        Some(total) => u64::from(query.page()).saturating_mul(u64::from(query.per_page())) < total,
        None => page.has_more(),
    }
}

fn key_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
