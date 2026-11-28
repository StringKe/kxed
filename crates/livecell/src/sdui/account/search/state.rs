//! 全局搜索的运行时状态：搜索词、上一次成功的结果快照与取数状态。搜索词是一次性状态，只活在持有进程的组件里，不进 URL；换页之后重新键入即可。

use super::source::{
    ErasedGlobalSearchSource, GlobalSearchError, GlobalSearchSource, SearchQuery, SearchResult,
};
use crate::sdui::{ComponentEvent, ComponentOperation, Viewer, MAX_SEARCH_CHARS};
use serde_json::Value;
use std::sync::Arc;

/// 搜索状态在 field store 里的顶层命名空间。它不是 `$field.*`，runtime 因此把更新原样转发给组件，而不是自己吃掉。
pub const SEARCH_FIELD_ROOT: &str = "$search";

/// 搜索词在本命名空间下的键，完整路径形如 `$search.global.term`。
pub const KEY_TERM: &str = "term";

/// 短于这个长度不发查询：一两个字母能命中整库，面板会退化成一份随机清单。
pub const DEFAULT_MIN_LENGTH: usize = 2;

/// 取数状态。失败时保留上一批结果，面板显示上一批结果加错误条，而不是一片空白。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SearchStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed(GlobalSearchError),
}

impl SearchStatus {
    pub const fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    pub const fn error(&self) -> Option<&GlobalSearchError> {
        match self {
            Self::Failed(error) => Some(error),
            _ => None,
        }
    }
}

/// 一条事件对这个搜索框的意义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchEvent {
    /// 目标不属于本搜索框，调用方必须原样放行给其他组件。
    Ignored,
    /// 已应用，但搜索词没变，不需要重新取数。
    Unchanged,
    /// 搜索词变了，需要重新取数。
    Reload,
}

impl SearchEvent {
    pub const fn is_applied(self) -> bool {
        matches!(self, Self::Unchanged | Self::Reload)
    }
}

/// 一个全局搜索框的完整状态。`name` 同时是 store 命名段，必须是 field path 安全的普通标识符（字母、数字、`_` 与 `-`），一页多个搜索框时各用各的名字。
#[derive(Clone)]
pub struct GlobalSearchState {
    name: String,
    term: String,
    results: Vec<SearchResult>,
    status: SearchStatus,
    source: Arc<dyn ErasedGlobalSearchSource>,
    limit: usize,
    min_length: usize,
    scope: Vec<String>,
}

impl GlobalSearchState {
    pub fn new(name: impl Into<String>, source: impl GlobalSearchSource) -> Self {
        Self {
            name: name.into(),
            term: String::new(),
            results: Vec::new(),
            status: SearchStatus::Idle,
            source: Arc::new(source),
            limit: super::source::DEFAULT_SEARCH_LIMIT,
            min_length: DEFAULT_MIN_LENGTH,
            scope: Vec::new(),
        }
    }

    /// 数据源能搜的范围，例如各类记录的名称。占位文字据此写出搜什么，空表示没有可列的范围。
    pub fn with_scope(mut self, scope: Vec<String>) -> Self {
        self.scope = scope;
        self
    }

    pub fn scope(&self) -> &[String] {
        &self.scope
    }

    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }

    pub fn min_length(mut self, min_length: usize) -> Self {
        self.min_length = min_length;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn term(&self) -> &str {
        &self.term
    }

    pub fn results(&self) -> &[SearchResult] {
        &self.results
    }

    pub const fn status(&self) -> &SearchStatus {
        &self.status
    }

    pub const fn limit(&self) -> usize {
        self.limit
    }

    pub const fn min_length_value(&self) -> usize {
        self.min_length
    }

    /// 搜索词是否够长到值得发查询。面板据此决定显示提示还是结果。
    pub fn is_searchable(&self) -> bool {
        self.term.trim().chars().count() >= self.min_length
    }

    /// 本搜索框在 field store 里的命名空间，例如 `$search.global`。
    pub fn field_root(&self) -> String {
        format!("{}.{}", SEARCH_FIELD_ROOT, self.name)
    }

    pub fn term_path(&self) -> String {
        format!("{}.{}", self.field_root(), KEY_TERM)
    }

    pub fn term_target(&self) -> String {
        format!("field:{}", self.term_path())
    }

    /// 直接写入搜索词，供 mount 阶段从外部状态回填。超过 `MAX_SEARCH_CHARS` 的部分被截掉。
    pub fn set_term(&mut self, term: impl Into<String>) {
        self.term = bounded(term.into());
    }

    /// 清空搜索词与结果，回到初始态。
    pub fn clear(&mut self) {
        self.term.clear();
        self.results.clear();
        self.status = SearchStatus::Idle;
    }

    /// 应用一条事件。目标不属于本搜索框一律 `Ignored`：一页多个搜索框时，`global` 的输入绝不能落到 `orders` 上。
    pub fn apply_event(&mut self, event: &ComponentEvent) -> SearchEvent {
        let ComponentOperation::Update { value } = &event.operation else {
            return SearchEvent::Ignored;
        };
        if event.target != self.term_target() {
            return SearchEvent::Ignored;
        }
        let term = bounded(text(value));
        if term == self.term {
            return SearchEvent::Unchanged;
        }
        self.term = term;
        SearchEvent::Reload
    }

    /// 应用事件，需要时顺带取数。组件的 `event` 直接把事件转发到这里即可。
    pub async fn handle_event(&mut self, event: &ComponentEvent, viewer: &Viewer) -> SearchEvent {
        let outcome = self.apply_event(event);
        if outcome == SearchEvent::Reload {
            self.load(viewer).await;
        }
        outcome
    }

    /// 按当前搜索词取一批结果。词不够长时不发查询，直接清空结果回到初始态。
    pub async fn load(&mut self, viewer: &Viewer) {
        if !self.is_searchable() {
            self.results.clear();
            self.status = SearchStatus::Idle;
            return;
        }
        let source = Arc::clone(&self.source);
        let query = SearchQuery::new(self.term.trim())
            .with_limit(self.limit)
            .for_viewer(viewer.clone());
        self.status = SearchStatus::Loading;
        match ErasedGlobalSearchSource::search(&*source, &query).await {
            Ok(mut results) => {
                results.truncate(self.limit);
                self.results = results;
                self.status = SearchStatus::Ready;
            }
            Err(error) => self.status = SearchStatus::Failed(error),
        }
    }
}

fn bounded(mut term: String) -> String {
    if let Some((end, _)) = term.char_indices().nth(MAX_SEARCH_CHARS) {
        term.truncate(end);
    }
    term
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}
