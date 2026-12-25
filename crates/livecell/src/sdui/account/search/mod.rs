//! 全局搜索：输入框加结果面板。路径是「输入 -> event -> 异步取数 -> morph 结果面板」，render 同步，因此面板只读 `GlobalSearchState` 里已经取回的结果。

mod component;
mod panel;
mod source;
mod state;

pub use component::{DEFAULT_SEARCH_DEBOUNCE, GlobalSearch};
pub use source::{
    DEFAULT_SEARCH_LIMIT, GlobalSearchError, GlobalSearchSource, SearchLoader, SearchQuery,
    SearchResult, search_loader,
};
pub use state::{
    DEFAULT_MIN_LENGTH, GlobalSearchState, KEY_TERM, SEARCH_FIELD_ROOT, SearchEvent, SearchStatus,
};
