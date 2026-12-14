//! 自定义页面共用的上下文：店铺 service、成员准入与本页所在 Panel 的路径前缀。

use crate::shop::{Members, Shop};
use kxed::plugins::livecell::fly::{ResourceAccess, ResourceError, ResourceOperation};
use kxed::plugins::livecell::sdui::{
    ClosureCtx, LiveError, LiveResult, MemoryRecords, RecordPage, RecordSource, SearchQuery,
    TableQuery, Viewer,
};
use kxed::serde_json::Value;

#[derive(Clone)]
pub struct PageCtx {
    pub shop: Shop,
    pub members: Members,
    /// 本页所在 Panel 的路径前缀，页内链接因此留在同一种布局里。
    pub base: &'static str,
}

impl PageCtx {
    pub fn new(shop: Shop, members: Members, base: &'static str) -> Self {
        Self {
            shop,
            members,
            base,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// Fly 列表页的筛选链接：表格名是列表地址去掉首尾斜杠、其余斜杠换成 `-`。
    pub fn filtered(&self, resource: &str, filter: &str, value: &str) -> String {
        let table = format!("{}{resource}", self.base)
            .trim_matches('/')
            .replace('/', "-");
        format!("{}{resource}?{table}_f_{filter}={value}", self.base)
    }

    /// 自定义页的 mount 与事件各查一次，被移出店铺的账户下一次操作就被拒绝。
    pub async fn admit(&self, viewer: &Viewer) -> LiveResult {
        match self.members.admits(viewer).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(LiveError::forbidden("只有店铺成员可以打开这个页面")),
            Err(error) => Err(LiveError::unavailable(error.message().to_owned())),
        }
    }

    /// 仪表盘卡片取数前的准入：不是店铺成员时卡片显示无权。
    pub async fn require(&self, viewer: &Viewer) -> Result<(), ResourceError> {
        if self.members.admits(viewer).await? {
            Ok(())
        } else {
            Err(ResourceError::denied("只有店铺成员可以查看"))
        }
    }

    /// Resource 的 `access`：店铺成员有 `allowed` 列出的操作，其他人什么都没有。
    pub async fn access(
        &self,
        viewer: &Viewer,
        allowed: &[ResourceOperation],
    ) -> Result<ResourceAccess, ResourceError> {
        if !self.members.admits(viewer).await? {
            return Ok(ResourceAccess::none());
        }
        Ok(allowed
            .iter()
            .fold(ResourceAccess::none(), |access, operation| {
                access.allow(*operation)
            }))
    }
}

/// 表单提交面的取值读取。选项与数字输入可能回传字符串，也可能回传数字，两种都认。
pub fn text(data: &Value, key: &str) -> String {
    match data.get(key) {
        Some(Value::String(text)) => text.trim().to_owned(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

pub fn number(data: &Value, key: &str) -> f64 {
    match data.get(key) {
        Some(Value::Number(number)) => number.as_f64().unwrap_or_default(),
        Some(Value::String(text)) => text.trim().parse().unwrap_or_default(),
        _ => 0.0,
    }
}

pub fn int(data: &Value, key: &str) -> i64 {
    number(data, key).round() as i64
}

pub fn list(data: &Value, key: &str) -> Vec<String> {
    match data.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect(),
        Some(Value::String(text)) => crate::shop::split_list(text),
        _ => Vec::new(),
    }
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn admits(row: &Value, name: &str, expected: &Value) -> bool {
    if let Some(field) = name.strip_suffix("_from") {
        return scalar(expected).is_empty()
            || scalar(&row[field]).as_str() >= scalar(expected).as_str();
    }
    if let Some(field) = name.strip_suffix("_to") {
        let bound = scalar(expected);
        return bound.is_empty()
            || scalar(&row[field])
                .get(..bound.len())
                .is_some_and(|day| day <= bound.as_str());
    }
    if let Some(field) = name.strip_suffix("_min") {
        return numeric_bound(row, field, expected, true);
    }
    if let Some(field) = name.strip_suffix("_max") {
        return numeric_bound(row, field, expected, false);
    }
    if let Some(field) = name.strip_suffix("_prefix") {
        let needle = scalar(expected);
        return needle.is_empty()
            || scalar(&row[field])
                .to_lowercase()
                .starts_with(&needle.to_lowercase());
    }
    if let Some(field) = name.strip_suffix("_contains") {
        let needle = scalar(expected);
        return needle.is_empty()
            || scalar(&row[field])
                .to_lowercase()
                .contains(&needle.to_lowercase());
    }
    let actual = scalar(&row[name]);
    match expected {
        Value::Array(options) => {
            options.is_empty() || options.iter().any(|option| scalar(option) == actual)
        }
        other => scalar(other).is_empty() || scalar(other) == actual,
    }
}

fn numeric_bound(row: &Value, field: &str, expected: &Value, lower: bool) -> bool {
    let bound_text = scalar(expected);
    if bound_text.trim().is_empty() {
        return true;
    }
    let Ok(bound) = bound_text.trim().parse::<f64>() else {
        return false;
    };
    let actual_text = scalar(&row[field]);
    let Ok(actual) = actual_text.trim().parse::<f64>() else {
        return false;
    };
    if lower {
        actual >= bound
    } else {
        actual <= bound
    }
}

/// 筛选控件回传的是字符串，行里是数字与布尔；日期区间以 `<列>_from`、`<列>_to` 两个键回传。
/// 这里按文本形式先筛一遍，再把搜索、排序与分页交给 `MemoryRecords`。
pub async fn memory_list(
    rows: Vec<Value>,
    query: &TableQuery,
    searchable: &[&str],
) -> Result<RecordPage, ResourceError> {
    let filters = query.filters();
    let rows = rows.into_iter().filter(|row| {
        filters
            .iter()
            .all(|(name, expected)| admits(row, name, expected))
    });
    filtered_page(rows, query, searchable).await
}

pub async fn filtered_page(
    rows: impl IntoIterator<Item = Value>,
    query: &TableQuery,
    searchable: &[&str],
) -> Result<RecordPage, ResourceError> {
    let mut rest = query.clone();
    rest.clear_filters();
    if query.uses_cursor() {
        rest.set_cursor(query.cursor().map(str::to_owned));
    } else {
        rest.set_page(query.page());
    }
    Ok(MemoryRecords::new(rows)
        .searchable(searchable.iter().copied())
        .load(&rest)
        .await?)
}

/// 顶栏全局搜索的取数：任一字段包含搜索词（忽略大小写）的行，至多 `query.limit()` 条。
pub fn memory_search(
    rows: Vec<Value>,
    query: &SearchQuery,
    searchable: &[&str],
) -> Result<Option<Vec<Value>>, ResourceError> {
    let term = query.term().trim().to_lowercase();
    let hits = rows
        .into_iter()
        .filter(|row| {
            searchable
                .iter()
                .any(|name| scalar(&row[*name]).to_lowercase().contains(&term))
        })
        .take(query.limit())
        .collect();
    Ok(Some(hits))
}

/// 按行求值的文本：表格列的说明行与链接读同一行记录里的另一个字段。
pub fn field(name: &'static str) -> impl Fn(&ClosureCtx<'_>) -> String + Send + Sync + 'static {
    move |ctx| ctx.get(name).map(scalar).unwrap_or_default()
}

/// 地址查询串里的一个参数。这里只读页面自己写出的数字与短代码，不需要百分号解码。
pub fn query_param<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    query?
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, _)| *name == key)
        .map(|(_, value)| value)
}

pub const READ: &[ResourceOperation] = &[ResourceOperation::List, ResourceOperation::View];
pub const ALL: &[ResourceOperation] = &[
    ResourceOperation::List,
    ResourceOperation::View,
    ResourceOperation::Create,
    ResourceOperation::Update,
    ResourceOperation::Delete,
];
