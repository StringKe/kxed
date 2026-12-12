//! 全局搜索的取数契约。这里只有「按一个词取一批结果」这一个语义，没有索引、权重与查询构造器概念，SQL、搜索引擎与内存集合都能实现它。

use crate::sdui::{ComponentFuture, IntoIcon, PreEscaped, Viewer};
use std::fmt;
use std::future::Future;
use std::sync::Arc;

/// 一次搜索最多返回多少条结果。面板是键盘可遍历的下拉，条数超过屏幕就失去意义。
pub const DEFAULT_SEARCH_LIMIT: usize = 20;

/// 一次搜索请求。`viewer` 随查询下发，实现据此按身份与租户收窄结果集。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    term: String,
    limit: usize,
    viewer: Viewer,
}

impl SearchQuery {
    pub fn new(term: impl Into<String>) -> Self {
        Self {
            term: term.into(),
            limit: DEFAULT_SEARCH_LIMIT,
            viewer: Viewer::anonymous(),
        }
    }

    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    pub fn for_viewer(mut self, viewer: Viewer) -> Self {
        self.viewer = viewer;
        self
    }

    pub fn term(&self) -> &str {
        &self.term
    }

    pub const fn limit(&self) -> usize {
        self.limit
    }

    pub const fn viewer(&self) -> &Viewer {
        &self.viewer
    }
}

/// 一条搜索结果。`group` 决定它落在结果面板的哪一段，缺省归入未分组段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    title: String,
    url: String,
    description: Option<String>,
    icon: Option<PreEscaped<String>>,
    group: Option<String>,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Option,
    Failure,
    Notice,
}

impl SearchResult {
    pub fn new(title: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            url: url.into(),
            description: None,
            icon: None,
            group: None,
            kind: Kind::Option,
        }
    }

    /// 一个分组取数失败时的说明行：面板在该组里把 `message` 写成提示，它不是可选结果，没有链接，上下键跳过它。聚合多个数据域的数据源用它让一组失败不拖垮其他组。
    pub fn failed(group: impl Into<String>, message: impl Into<String>) -> Self {
        let mut result = Self::new(message, String::new()).group(group);
        result.kind = Kind::Failure;
        result
    }

    /// 没有任何命中时数据源自己写的说明行，例如告诉读者哪些范围可以搜。面板按空结果提示的样式显示它，它不是可选结果，没有链接，上下键跳过它。
    pub fn notice(message: impl Into<String>) -> Self {
        let mut result = Self::new(message, String::new());
        result.kind = Kind::Notice;
        result
    }

    pub const fn is_failure(&self) -> bool {
        matches!(self.kind, Kind::Failure)
    }

    pub const fn is_notice(&self) -> bool {
        matches!(self.kind, Kind::Notice)
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.icon = Some(icon.into_icon());
        self
    }

    pub fn group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn description_text(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub const fn icon_html(&self) -> Option<&PreEscaped<String>> {
        self.icon.as_ref()
    }

    pub fn group_name(&self) -> Option<&str> {
        self.group.as_deref()
    }
}

/// 搜索失败。面板显示错误而不是清空输入，用户不必重新键入。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalSearchError {
    message: String,
}

impl GlobalSearchError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for GlobalSearchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for GlobalSearchError {}

impl From<String> for GlobalSearchError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for GlobalSearchError {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}

/// 全局搜索取数的唯一入口，实现方写 `async fn search`。实现方自己聚合多个数据域，并按 `SearchResult::group` 标出每条结果的来源。
pub trait GlobalSearchSource: Send + Sync + 'static {
    fn search(
        &self,
        query: &SearchQuery,
    ) -> impl Future<Output = Result<Vec<SearchResult>, GlobalSearchError>> + Send;
}

/// 同一个数据源要交给多个搜索框，或调用方还要留一份句柄时传它的 `Arc`。
impl<S: GlobalSearchSource> GlobalSearchSource for Arc<S> {
    fn search(
        &self,
        query: &SearchQuery,
    ) -> impl Future<Output = Result<Vec<SearchResult>, GlobalSearchError>> + Send {
        GlobalSearchSource::search(&**self, query)
    }
}

/// `GlobalSearchState` 克隆后共享同一个数据源，返回 `impl Future` 的 trait 不能做成 trait object，经这一层装箱。
pub(crate) trait ErasedGlobalSearchSource: Send + Sync + 'static {
    fn search<'a>(
        &'a self,
        query: &'a SearchQuery,
    ) -> ComponentFuture<'a, Result<Vec<SearchResult>, GlobalSearchError>>;
}

impl<S: GlobalSearchSource> ErasedGlobalSearchSource for S {
    fn search<'a>(
        &'a self,
        query: &'a SearchQuery,
    ) -> ComponentFuture<'a, Result<Vec<SearchResult>, GlobalSearchError>> {
        Box::pin(GlobalSearchSource::search(self, query))
    }
}

/// 闭包数据源：手里已有的异步查询函数可以直接接上，不必写 trait impl。
pub struct SearchLoader<F> {
    search: F,
}

impl<F, Fut> SearchLoader<F>
where
    F: Fn(SearchQuery) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Vec<SearchResult>, GlobalSearchError>> + Send + 'static,
{
    pub fn new(search: F) -> Self {
        Self { search }
    }
}

impl<F, Fut> GlobalSearchSource for SearchLoader<F>
where
    F: Fn(SearchQuery) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Vec<SearchResult>, GlobalSearchError>> + Send + 'static,
{
    fn search(
        &self,
        query: &SearchQuery,
    ) -> impl Future<Output = Result<Vec<SearchResult>, GlobalSearchError>> + Send {
        (self.search)(query.clone())
    }
}

/// 把异步搜索闭包包成数据源，直接交给 `GlobalSearchState::new`。
pub fn search_loader<F, Fut>(search: F) -> SearchLoader<F>
where
    F: Fn(SearchQuery) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Vec<SearchResult>, GlobalSearchError>> + Send + 'static,
{
    SearchLoader::new(search)
}
