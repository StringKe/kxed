//! 表格数据的搬运类型：一行记录、一页结果与取数错误。行用 `serde_json::Value` 表示，列闭包以整条记录为求值根，这里因此不认识任何字段类型。

use super::PageCursors;
pub use super::error::RecordError;
use super::group::{RecordGroup, summaries_value};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, OnceLock};

/// 一行记录。key 是行的稳定身份，morph 复用 DOM 与行选择都按它对齐。
/// 树形表格里 key 在整棵树内唯一，`children` 为 None 且 `lazy` 为真表示子行尚未取回，展开时经 `RecordSource::children` 懒加载。
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    key: String,
    value: Value,
    children: Option<Vec<Record>>,
    lazy: bool,
}

impl Record {
    pub fn new(key: impl Into<String>, value: Value) -> Self {
        Self {
            key: key.into(),
            value,
            children: None,
            lazy: false,
        }
    }

    /// 已经取回的子行。空集合表示叶子。
    pub fn with_children(mut self, children: impl IntoIterator<Item = Record>) -> Self {
        self.children = Some(children.into_iter().collect());
        self.lazy = false;
        self
    }

    /// 标记这一行有子行但尚未取回，首列因此渲染展开按钮。
    pub fn with_lazy_children(mut self) -> Self {
        self.children = None;
        self.lazy = true;
        self
    }

    pub fn children(&self) -> Option<&[Record]> {
        self.children.as_deref()
    }

    /// 这一行能否展开：有已取回的子行，或声明了懒加载子行。
    pub fn has_children(&self) -> bool {
        self.lazy
            || self
                .children
                .as_ref()
                .is_some_and(|children| !children.is_empty())
    }

    /// 子行已声明懒加载但还没取回。
    pub const fn awaits_children(&self) -> bool {
        self.lazy && self.children.is_none()
    }

    pub(crate) fn attach_children(&mut self, children: Vec<Record>) {
        self.children = Some(children);
        self.lazy = false;
    }

    pub(crate) fn children_mut(&mut self) -> Option<&mut Vec<Record>> {
        self.children.as_mut()
    }

    /// 按 key_field 从记录里取身份。字段缺席或不是标量时回落到行序号，因为没有身份的行在 morph 之后会和邻行对错位置。
    pub fn keyed(value: Value, key_field: &str, index: usize) -> Self {
        let key = match value.get(key_field) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Number(number)) => number.to_string(),
            Some(Value::Bool(flag)) => flag.to_string(),
            _ => index.to_string(),
        };
        Self::new(key, value)
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub const fn value(&self) -> &Value {
        &self.value
    }

    /// 原地修改本行投影的 JSON 载荷（如分页后批量回填外键显示名）。
    pub fn value_mut(&mut self) -> &mut Value {
        &mut self.value
    }

    pub fn into_value(self) -> Value {
        self.value
    }
}

/// 一次取数的结果。总数已知时分页控件渲染页码，未知时只渲染上一页与下一页。
/// 渲染是同步的，汇总值与分组边界因此必须随记录一起返回，而不是渲染时再去算。
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RecordPage {
    records: Arc<Vec<Record>>,
    total: Option<u64>,
    has_more: bool,
    summaries: BTreeMap<String, Value>,
    groups: Vec<RecordGroup>,
    cursors: Option<PageCursors>,
}

fn empty_records() -> Arc<Vec<Record>> {
    static EMPTY: OnceLock<Arc<Vec<Record>>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::new(Vec::new())))
}

impl Default for RecordPage {
    fn default() -> Self {
        Self {
            records: empty_records(),
            total: None,
            has_more: false,
            summaries: BTreeMap::new(),
            groups: Vec::new(),
            cursors: None,
        }
    }
}

impl RecordPage {
    /// 外部唯一的构造入口，其余状态用 `with_*` 追加。
    pub fn new(records: impl IntoIterator<Item = Record>) -> Self {
        let records: Vec<Record> = records.into_iter().collect();
        let records = if records.is_empty() {
            empty_records()
        } else {
            Arc::new(records)
        };
        Self {
            records,
            total: None,
            has_more: false,
            summaries: BTreeMap::new(),
            groups: Vec::new(),
            cursors: None,
        }
    }

    pub fn with_total(mut self, total: u64) -> Self {
        self.total = Some(total);
        self
    }

    /// 未统计总数的页码数据源用这一位表达后面还有记录。
    pub fn with_more(mut self, has_more: bool) -> Self {
        self.has_more = has_more;
        self
    }

    /// 游标由数据源产生，分页组件只负责把它带到下一次查询。
    pub fn with_cursors(mut self, previous: Option<String>, next: Option<String>) -> Self {
        self.cursors = Some(PageCursors::new(previous, next));
        self
    }

    pub const fn cursors(&self) -> Option<&PageCursors> {
        self.cursors.as_ref()
    }

    /// 整个结果集的汇总值，键是列名。列只声明如何渲染这个值，如何算属于数据源，自定义汇总因此不需要额外的 trait。
    pub fn with_summaries<K: Into<String>>(
        mut self,
        summaries: impl IntoIterator<Item = (K, Value)>,
    ) -> Self {
        self.summaries = summaries
            .into_iter()
            .map(|(name, value)| (name.into(), value))
            .collect();
        self
    }

    /// 本页的分组边界，必须按 `start` 递增且互不重叠。
    pub fn with_groups(mut self, groups: impl IntoIterator<Item = RecordGroup>) -> Self {
        self.groups = groups.into_iter().collect();
        self
    }

    pub fn records(&self) -> &[Record] {
        self.records.as_slice()
    }

    pub(crate) fn records_mut(&mut self) -> &mut Vec<Record> {
        Arc::make_mut(&mut self.records)
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub const fn total(&self) -> Option<u64> {
        self.total
    }

    pub const fn has_more(&self) -> bool {
        match &self.cursors {
            Some(cursors) => cursors.has_next(),
            None => self.has_more,
        }
    }

    pub const fn summaries(&self) -> &BTreeMap<String, Value> {
        &self.summaries
    }

    pub fn summary(&self, name: &str) -> Option<&Value> {
        self.summaries.get(name)
    }

    pub fn has_summaries(&self) -> bool {
        !self.summaries.is_empty()
    }

    /// 汇总闭包的求值根，列的 summary 闭包按列名从这里取值。
    pub fn summaries_value(&self) -> Value {
        summaries_value(&self.summaries)
    }

    pub fn groups(&self) -> &[RecordGroup] {
        &self.groups
    }

    /// 总页数。空表也算一页，分页控件因此不必处理 0 页这种边界。
    pub fn page_count(&self, per_page: u32) -> Option<u32> {
        let per_page = u64::from(per_page.max(1));
        let pages = self.total?.div_ceil(per_page).max(1);
        Some(pages.min(u64::from(u32::MAX)) as u32)
    }

    /// 同步转换本页所有记录，自动保留 `total`、`has_more`、`summaries`、`groups` 与 `cursors`。
    pub fn map_records(mut self, mut f: impl FnMut(Record) -> Record) -> Self {
        let records = match Arc::try_unwrap(self.records) {
            Ok(records) => records,
            Err(shared) => (*shared).clone(),
        };
        let mapped: Vec<Record> = records.into_iter().map(&mut f).collect();
        self.records = if mapped.is_empty() {
            empty_records()
        } else {
            Arc::new(mapped)
        };
        self
    }

    /// 异步批量富化本页记录，自动保留全部元信息；当前页为空时跳过回调。
    pub async fn try_map_records_async<E, F, Fut>(mut self, enrich: F) -> Result<Self, E>
    where
        F: FnOnce(Vec<Record>) -> Fut,
        Fut: Future<Output = Result<Vec<Record>, E>>,
    {
        if self.records.is_empty() {
            return Ok(self);
        }
        let records = match Arc::try_unwrap(self.records) {
            Ok(records) => records,
            Err(shared) => (*shared).clone(),
        };
        let enriched = enrich(records).await?;
        self.records = if enriched.is_empty() {
            empty_records()
        } else {
            Arc::new(enriched)
        };
        Ok(self)
    }
}
