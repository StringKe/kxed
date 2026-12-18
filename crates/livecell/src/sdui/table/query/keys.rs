//! 前后端共享的类型化筛选键与键集合展开协议：以零开销 `Copy` 常量定义筛选键，防止 UI 控件与后端查询键名或后缀漂移。

use super::{FilterValueError, NumberRange, TableQuery, UtcDateRange};

/// 单值、多选与单日筛选键，支持 `const` 声明并在 UI 控件与后端查询间复用。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FilterKey {
    name: &'static str,
}

impl FilterKey {
    pub const fn new(name: &'static str) -> Self {
        Self { name }
    }

    pub const fn name(self) -> &'static str {
        self.name
    }

    /// 展开为底层 `TableQuery` 键名列表。
    pub fn keys(self) -> Vec<String> {
        vec![self.name.to_owned()]
    }

    pub fn str(self, query: &TableQuery) -> Option<&str> {
        query.filter_str(self.name)
    }

    pub fn text(self, query: &TableQuery) -> Option<String> {
        query.filter_text(self.name)
    }

    pub fn bool(self, query: &TableQuery) -> Option<bool> {
        query.filter_bool(self.name)
    }

    pub fn i64(self, query: &TableQuery) -> Result<Option<i64>, FilterValueError> {
        query.filter_i64(self.name)
    }

    pub fn u64(self, query: &TableQuery) -> Result<Option<u64>, FilterValueError> {
        query.filter_u64(self.name)
    }

    pub fn f64(self, query: &TableQuery) -> Result<Option<f64>, FilterValueError> {
        query.filter_f64(self.name)
    }

    pub fn strings(self, query: &TableQuery) -> Vec<String> {
        query.filter_strings(self.name)
    }

    pub fn date(self, query: &TableQuery) -> Result<Option<String>, FilterValueError> {
        query.filter_date(self.name)
    }
}

/// 日期区间筛选键，自动对应 `<base>_from` 与 `<base>_to` 两个查询键。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateRangeKey {
    base: &'static str,
}

impl DateRangeKey {
    pub const fn new(base: &'static str) -> Self {
        Self { base }
    }

    pub const fn base(self) -> &'static str {
        self.base
    }

    #[allow(clippy::wrong_self_convention)]
    pub fn from_key(self) -> String {
        format!("{}_from", self.base)
    }

    pub fn to_key(self) -> String {
        format!("{}_to", self.base)
    }

    /// 自动展开为 `[<base>_from, <base>_to]`。
    pub fn keys(self) -> Vec<String> {
        vec![self.from_key(), self.to_key()]
    }

    /// 按当前查看者时区（缺省 UTC）读取 UTC 半开区间 `[start, end_exclusive)`。
    pub fn read(self, query: &TableQuery) -> Result<Option<UtcDateRange>, FilterValueError> {
        query.filter_date_range(self.base)
    }

    /// 按指定 IANA 时区（`None` 表示 UTC）读取 UTC 半开区间 `[start, end_exclusive)`。
    pub fn read_in_tz(
        self,
        query: &TableQuery,
        iana_tz: Option<&str>,
    ) -> Result<Option<UtcDateRange>, FilterValueError> {
        query.filter_date_range_in_tz(self.base, iana_tz)
    }
}

/// 数值闭区间筛选键，自动对应 `<base>_min` 与 `<base>_max` 两个查询键。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NumberRangeKey {
    base: &'static str,
}

impl NumberRangeKey {
    pub const fn new(base: &'static str) -> Self {
        Self { base }
    }

    pub const fn base(self) -> &'static str {
        self.base
    }

    pub fn min_key(self) -> String {
        format!("{}_min", self.base)
    }

    pub fn max_key(self) -> String {
        format!("{}_max", self.base)
    }

    /// 自动展开为 `[<base>_min, <base>_max]`。
    pub fn keys(self) -> Vec<String> {
        vec![self.min_key(), self.max_key()]
    }

    pub fn read_i64(
        self,
        query: &TableQuery,
    ) -> Result<Option<NumberRange<i64>>, FilterValueError> {
        query.filter_number_range_i64(self.base)
    }

    pub fn read_f64(
        self,
        query: &TableQuery,
    ) -> Result<Option<NumberRange<f64>>, FilterValueError> {
        query.filter_number_range_f64(self.base)
    }
}

/// 批量多行文本筛选键，同时绑定最大项数上限，让 UI 与服务端共享同一条硬边界。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BatchKey {
    name: &'static str,
    max_items: usize,
}

impl BatchKey {
    pub const fn new(name: &'static str, max_items: usize) -> Self {
        Self { name, max_items }
    }

    pub const fn name(self) -> &'static str {
        self.name
    }

    pub const fn max_items(self) -> usize {
        self.max_items
    }

    /// 展开为底层 `TableQuery` 键名列表。
    pub fn keys(self) -> Vec<String> {
        vec![self.name.to_owned()]
    }

    /// 按逗号与换行拆分并保序去重，超 `max_items` 返回 `TooManyItems`。
    pub fn read(self, query: &TableQuery) -> Result<Vec<String>, FilterValueError> {
        query.filter_batch(self.name, self.max_items)
    }
}

/// 筛选键集合展开协议：统一接收原始键名、类型化键与集合，自动展开区间后缀并保序去重。
pub trait FilterKeySet {
    fn expand_keys(&self) -> Vec<String>;
}

impl FilterKeySet for str {
    fn expand_keys(&self) -> Vec<String> {
        vec![self.to_owned()]
    }
}

impl FilterKeySet for String {
    fn expand_keys(&self) -> Vec<String> {
        vec![self.clone()]
    }
}

impl FilterKeySet for FilterKey {
    fn expand_keys(&self) -> Vec<String> {
        self.keys()
    }
}

impl FilterKeySet for DateRangeKey {
    fn expand_keys(&self) -> Vec<String> {
        self.keys()
    }
}

impl FilterKeySet for NumberRangeKey {
    fn expand_keys(&self) -> Vec<String> {
        self.keys()
    }
}

impl FilterKeySet for BatchKey {
    fn expand_keys(&self) -> Vec<String> {
        self.keys()
    }
}

impl<T: FilterKeySet + ?Sized> FilterKeySet for &T {
    fn expand_keys(&self) -> Vec<String> {
        (**self).expand_keys()
    }
}

impl<T: FilterKeySet> FilterKeySet for [T] {
    fn expand_keys(&self) -> Vec<String> {
        expand_iter(self.iter())
    }
}

impl<T: FilterKeySet, const N: usize> FilterKeySet for [T; N] {
    fn expand_keys(&self) -> Vec<String> {
        expand_iter(self.iter())
    }
}

impl<T: FilterKeySet> FilterKeySet for Vec<T> {
    fn expand_keys(&self) -> Vec<String> {
        expand_iter(self.iter())
    }
}

impl<A: FilterKeySet, B: FilterKeySet> FilterKeySet for (A, B) {
    fn expand_keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        push_unique(&mut out, self.0.expand_keys());
        push_unique(&mut out, self.1.expand_keys());
        out
    }
}

impl<A: FilterKeySet, B: FilterKeySet, C: FilterKeySet> FilterKeySet for (A, B, C) {
    fn expand_keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        push_unique(&mut out, self.0.expand_keys());
        push_unique(&mut out, self.1.expand_keys());
        push_unique(&mut out, self.2.expand_keys());
        out
    }
}

impl<A: FilterKeySet, B: FilterKeySet, C: FilterKeySet, D: FilterKeySet> FilterKeySet
    for (A, B, C, D)
{
    fn expand_keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        push_unique(&mut out, self.0.expand_keys());
        push_unique(&mut out, self.1.expand_keys());
        push_unique(&mut out, self.2.expand_keys());
        push_unique(&mut out, self.3.expand_keys());
        out
    }
}

fn expand_iter<'a, T: FilterKeySet + 'a>(items: impl IntoIterator<Item = &'a T>) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        push_unique(&mut out, item.expand_keys());
    }
    out
}

fn push_unique(out: &mut Vec<String>, keys: Vec<String>) {
    for key in keys {
        if !out.contains(&key) {
            out.push(key);
        }
    }
}
