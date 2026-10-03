//! 全局搜索：输入框加结果面板。路径是「输入 -> event -> 异步取数 -> morph 结果面板」，
//! render 同步，因此面板只读 `GlobalSearchState` 里已经取回的结果。

mod component;
mod panel;
mod source;
mod state;

pub use component::{GlobalSearch, DEFAULT_SEARCH_DEBOUNCE};
pub use source::{
    search_loader, GlobalSearchError, GlobalSearchSource, SearchFuture, SearchLoader, SearchQuery,
    SearchResult, DEFAULT_SEARCH_LIMIT,
};
pub use state::{
    GlobalSearchState, SearchEvent, SearchStatus, DEFAULT_MIN_LENGTH, KEY_TERM, SEARCH_FIELD_ROOT,
};
