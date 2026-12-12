//! Panel 顶栏的跨 Resource 全局搜索：搜索框是 SDUI `GlobalSearch`，各 Resource 的列表地址先经 Panel 准入，放行的再按 Resource 分组并发取数；
//! 被拒的 Resource 整组不出现，一组失败只在该组里报错，其余组照常可选，权限没能确认的 Resource 同样不出现，结果末尾另有一条不点名的「结果可能不全」说明。

mod group;

pub(super) use group::searcher;

use super::hook_runtime::{wrap_shell_slot, RenderedFragment};
use super::resource::tenant_admits;
use super::Shared;
use crate::fly::AUTHORIZE_CONCURRENCY;
use crate::hooks::ShellHook;
use crate::sdui::{
    Closure, ComponentFuture, GlobalSearch, GlobalSearchError, GlobalSearchSource,
    GlobalSearchState, Language, MountCtx, RenderCtx, ResolvedNavigation, SchemaNode, SchemaRender,
    SearchQuery, SearchResult, Viewer, WarnWindow,
};
use futures_util::{stream, StreamExt};
use std::sync::{Arc, LazyLock};
use tokio::time::{timeout, Instant};

/// 顶栏搜索框在 field store 里的名字，事件目标是 `field:$search.fly-global.term`。
const SEARCH_NAME: &str = "fly-global";

/// 每个 Resource 一组至多这么多条：组多时总条数仍在一屏可扫读的范围。
const RESULTS_PER_GROUP: usize = 5;

/// 注册时登记，mount 时按本页路由参数（例如租户）绑定列表与详情地址。
pub(super) type Searcher = Arc<dyn Fn(&MountCtx<'_>) -> Option<BoundGroup> + Send + Sync>;

pub(super) type BoundSearcher =
    Arc<dyn Fn(SearchCall) -> ComponentFuture<'static, Outcome> + Send + Sync>;

/// `list` 是绑定后的列表地址，与导航条目、导出导入交给 `PanelAccess` 裁决的是同一个地址。
pub(super) struct BoundGroup {
    list: String,
    /// 占位文字里的范围名，取 Resource 的复数标签。
    label: String,
    searchable: bool,
    search: BoundSearcher,
}

/// 每次搜索都裁决一次，权限服务卡住时逐条 warn 会让日志量随键入速率增长。
static UNDECIDED: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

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

pub(super) enum Outcome {
    Hidden,
    Undecided,
    Shown(Group),
}

/// 本页的搜索状态；Panel 里没有 Resource 时为 `None`。
/// 占位文字列出的范围只取导航里已放行、且参与搜索的 Resource，与侧栏同一个准入结果，没有权限的 Resource 名字不会借占位文字露出。
pub(super) fn state(
    shared: &Arc<Shared>,
    ctx: &MountCtx<'_>,
    navigation: &ResolvedNavigation,
) -> Option<GlobalSearchState> {
    let groups: Vec<BoundGroup> = shared
        .searchers
        .iter()
        .filter_map(|searcher| searcher(ctx))
        .collect();
    if groups.is_empty() {
        return None;
    }
    let limit = groups.len() * (RESULTS_PER_GROUP + 1);
    let scope = groups
        .iter()
        .filter(|group| group.searchable && navigation.has_path(&group.list))
        .map(|group| group.label.clone())
        .collect();
    let tenant = shared
        .tenant_parameter
        .as_deref()
        .and_then(|name| ctx.param(name))
        .map(str::to_owned);
    let source = PanelSearch {
        shared: shared.clone(),
        tenant,
        groups,
        language: ctx.language(),
    };
    Some(
        GlobalSearchState::new(SEARCH_NAME, source)
            .with_limit(limit)
            .with_scope(scope),
    )
}

pub(super) fn render(ctx: &RenderCtx<'_>, state: &GlobalSearchState) -> SchemaNode {
    let scope = state.scope().to_vec();
    let placeholder = if scope.is_empty() {
        crate::fly::i18n::msg("fly-search-placeholder")
    } else {
        Closure::new(move |ctx| {
            let builtin = crate::fly::i18n::builtin();
            let separator = builtin.text(ctx, "fly-search-scope-separator");
            let scope = scope.join(&separator).into();
            builtin.text_with(ctx, "fly-search-placeholder-scope", &[("scope", scope)])
        })
    };
    RenderedFragment::capture(|sink| {
        wrap_shell_slot(
            ctx,
            ShellHook::GlobalSearchBefore,
            |s| {
                ctx.render(
                    GlobalSearch::make(state)
                        .label(crate::fly::i18n::msg("fly-search-label"))
                        .placeholder(placeholder),
                    s,
                );
            },
            ShellHook::GlobalSearchAfter,
            sink,
        );
    })
    .into_node()
}

struct PanelSearch {
    shared: Arc<Shared>,
    tenant: Option<String>,
    groups: Vec<BoundGroup>,
    language: Language,
}

impl PanelSearch {
    /// 与导航、导出导入同一个准入：租户核对之后，全部列表地址在一次 `allows_paths` 里裁决，以导航期限为界。
    /// 拒绝不放行；裁决失败与到期返回 `None`，全部不放行，另写一条合并后的 warn。
    async fn admitted(&self, viewer: &Viewer) -> Option<Vec<bool>> {
        if !tenant_admits(&self.shared, viewer, |_| self.tenant.as_deref()) {
            return Some(vec![false; self.groups.len()]);
        }
        let lists: Vec<String> = self.groups.iter().map(|group| group.list.clone()).collect();
        let shared = &self.shared;
        let decision = shared.access.allows_paths(&shared.id, viewer, &lists);
        match timeout(shared.deadlines.navigation, decision).await {
            Ok(Ok(grants)) if grants.len() == lists.len() => Some(grants),
            _ => {
                if let Some(suppressed) = UNDECIDED.admit() {
                    tracing::warn!(target: "kxed::livecell", panel = %shared.id, suppressed, "Fly global search skipped its Resources because the panel access decision failed");
                }
                None
            }
        }
    }

    /// 没有命中时说明这个搜索框能搜哪些记录：范围只取本次确认放行并真的查过的 Resource，没有权限的 Resource 名字不会借它露出。
    fn nothing_found(&self, scope: &[String]) -> SearchResult {
        let separator = crate::fly::i18n::text(&self.language, "fly-search-scope-separator", &[]);
        let scope = scope.join(&separator).into();
        let message =
            crate::fly::i18n::text(&self.language, "fly-search-nothing", &[("scope", scope)]);
        SearchResult::notice(message)
    }

    /// 权限没能确认时的说明行：不点名 Resource，只告诉 viewer 结果可能不全。
    fn incomplete(&self) -> SearchResult {
        let text = |key| crate::fly::i18n::text(&self.language, key, &[]);
        SearchResult::failed(
            text("fly-search-incomplete"),
            text("fly-search-incomplete-detail"),
        )
    }
}

impl GlobalSearchSource for PanelSearch {
    /// 分组按 Resource 注册顺序排列，同时在途的分组至多 `AUTHORIZE_CONCURRENCY` 个。
    async fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>, GlobalSearchError> {
        let deadline = Instant::now() + self.shared.deadlines.round;
        let Some(admitted) = self.admitted(query.viewer()).await else {
            return Ok(vec![self.incomplete()]);
        };
        // 先落成 Vec：把借着 `self` 的闭包 Map 直接交给 stream 会让 future 的 Send 推导卡在高阶生命周期上。
        let calls: Vec<_> = self
            .groups
            .iter()
            .zip(admitted)
            .filter(|(_, admitted)| *admitted)
            .map(|(group, _)| {
                (group.search)(SearchCall {
                    viewer: query.viewer().clone(),
                    query: SearchQuery::new(query.term())
                        .with_limit(RESULTS_PER_GROUP)
                        .for_viewer(query.viewer().clone()),
                    language: self.language.clone(),
                    deadline,
                })
            })
            .collect();
        let outcomes: Vec<Outcome> = stream::iter(calls)
            .buffered(AUTHORIZE_CONCURRENCY)
            .collect()
            .await;
        let failed = crate::fly::i18n::text(&self.language, "fly-search-failed", &[]);
        let mut results = Vec::new();
        let mut scope = Vec::new();
        let mut undecided = false;
        for outcome in outcomes {
            match outcome {
                Outcome::Hidden => {}
                Outcome::Undecided => undecided = true,
                Outcome::Shown(Group {
                    label,
                    hits: Ok(hits),
                }) => {
                    scope.push(label);
                    results.extend(hits);
                }
                Outcome::Shown(Group {
                    label,
                    hits: Err(()),
                }) => {
                    results.push(SearchResult::failed(label, failed.clone()));
                }
            }
        }
        if undecided {
            results.push(self.incomplete());
        }
        if results.is_empty() && !scope.is_empty() {
            results.push(self.nothing_found(&scope));
        }
        Ok(results)
    }
}
