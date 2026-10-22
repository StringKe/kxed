//! Panel 顶栏的跨 Resource 全局搜索：搜索框是 SDUI `GlobalSearch`，数据源按 Resource 分组并发取数，
//! 被拒的 Resource 整组不出现，一组失败只在该组里报错，其余组照常可选。

mod group;

pub(super) use group::searcher;

use crate::AUTHORIZE_CONCURRENCY;
use futures_util::{stream, StreamExt};
use kxed_livecell_sdui::{
    ComponentFuture, GlobalSearch, GlobalSearchError, GlobalSearchSource, GlobalSearchState, Html,
    Language, MountCtx, RenderCtx, SchemaRender, SearchQuery, SearchResult, Viewer,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 顶栏搜索框在 field store 里的名字，事件目标是 `field:$search.fly-global.term`。
const SEARCH_NAME: &str = "fly-global";

/// 每个 Resource 一组至多这么多条：组多时总条数仍在一屏可扫读的范围。
const RESULTS_PER_GROUP: usize = 5;

/// 注册时登记，mount 时按本页路由参数（例如租户）绑定详情地址。
pub(super) type Searcher = Arc<dyn Fn(&MountCtx<'_>) -> Option<BoundSearcher> + Send + Sync>;

pub(super) type BoundSearcher =
    Arc<dyn Fn(SearchCall) -> ComponentFuture<'static, Option<Group>> + Send + Sync>;

pub(super) struct SearchCall {
    viewer: Viewer,
    query: SearchQuery,
    language: Language,
    deadline: Instant,
}

pub(super) struct Group {
    label: String,
    hits: Result<Vec<SearchResult>, ()>,
}

/// 本页的搜索状态；Panel 里没有 Resource 时为 `None`。`round` 是一次搜索全部分组的期限。
pub(super) fn state(
    searchers: &[Searcher],
    ctx: &MountCtx<'_>,
    round: Duration,
) -> Option<GlobalSearchState> {
    let groups: Vec<BoundSearcher> = searchers
        .iter()
        .filter_map(|searcher| searcher(ctx))
        .collect();
    if groups.is_empty() {
        return None;
    }
    let limit = groups.len() * (RESULTS_PER_GROUP + 1);
    let source = PanelSearch {
        groups,
        language: ctx.language(),
        round,
    };
    Some(GlobalSearchState::new(SEARCH_NAME, source).with_limit(limit))
}

pub(super) fn render(ctx: &RenderCtx<'_>, state: &GlobalSearchState) -> Html {
    ctx.render(
        GlobalSearch::make(state)
            .label(crate::i18n::msg("fly-search-label"))
            .placeholder(crate::i18n::msg("fly-search-placeholder")),
    )
}

struct PanelSearch {
    groups: Vec<BoundSearcher>,
    language: Language,
    round: Duration,
}

impl GlobalSearchSource for PanelSearch {
    /// 分组按 Resource 注册顺序排列，同时在途的分组至多 `AUTHORIZE_CONCURRENCY` 个。
    async fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>, GlobalSearchError> {
        let deadline = Instant::now() + self.round;
        // 先落成 Vec：把借着 `self` 的闭包 Map 直接交给 stream 会让 future 的 Send 推导卡在高阶生命周期上。
        let calls: Vec<_> = self
            .groups
            .iter()
            .map(|group| {
                group(SearchCall {
                    viewer: query.viewer().clone(),
                    query: SearchQuery::new(query.term())
                        .with_limit(RESULTS_PER_GROUP)
                        .for_viewer(query.viewer().clone()),
                    language: self.language.clone(),
                    deadline,
                })
            })
            .collect();
        let groups: Vec<Option<Group>> = stream::iter(calls)
            .buffered(AUTHORIZE_CONCURRENCY)
            .collect()
            .await;
        let failed = crate::i18n::text(&self.language, "fly-search-failed", &[]);
        Ok(groups
            .into_iter()
            .flatten()
            .flat_map(|group| match group.hits {
                Ok(hits) => hits,
                Err(()) => vec![SearchResult::failed(group.label, failed.clone())],
            })
            .collect())
    }
}
