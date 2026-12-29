use super::support::update;
use crate::sdui::account::{
    GlobalSearch, GlobalSearchError, GlobalSearchSource, GlobalSearchState, SearchEvent,
    SearchQuery, SearchResult,
};
use crate::sdui::{MAX_SEARCH_CHARS, Viewer};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 记下每次查询的词与调用次数，用来证明短词根本没有到达数据源。
struct Recorded {
    calls: AtomicUsize,
    terms: Mutex<Vec<String>>,
    results: Vec<SearchResult>,
}

impl Recorded {
    fn new(results: Vec<SearchResult>) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            terms: Mutex::new(Vec::new()),
            results,
        })
    }
}

impl GlobalSearchSource for Recorded {
    async fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>, GlobalSearchError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.terms.lock().unwrap().push(query.term().to_string());
        Ok(self.results.clone())
    }
}

/// 只成功一次的数据源，用来证明失败时上一批结果仍在。
struct Flaky {
    served: AtomicUsize,
}

impl GlobalSearchSource for Flaky {
    async fn search(&self, _query: &SearchQuery) -> Result<Vec<SearchResult>, GlobalSearchError> {
        if self.served.fetch_add(1, Ordering::SeqCst) == 0 {
            Ok(vec![SearchResult::new("Ada", "/people/ada")])
        } else {
            Err(GlobalSearchError::new("upstream unavailable"))
        }
    }
}

fn hits() -> Vec<SearchResult> {
    vec![
        SearchResult::new("Ada", "/people/ada")
            .description("Engineer")
            .group("People"),
        SearchResult::new("Order 12", "/orders/12").group("Orders"),
        SearchResult::new("Grace", "/people/grace").group("People"),
    ]
}

#[test]
fn input_is_wired_to_its_own_search_namespace() {
    let state = GlobalSearchState::new("global", Recorded::new(hits()));
    let html = GlobalSearch::make(&state)
        .debounce(Duration::from_millis(250))
        .render_to_string();

    assert!(html.contains("data-livecell-model=\"field:$search.global.term\""));
    assert!(html.contains("data-livecell-events=\"input\""));
    assert!(html.contains("data-livecell-debounce=\"250\""));
    assert!(html.contains("role=\"combobox\""));
    assert!(html.contains("id=\"kxed-search-global-panel\""));
    assert!(html.contains("aria-controls=\"kxed-search-global-panel\""));
}

#[tokio::test]
async fn events_for_another_search_box_are_ignored() {
    let source = Recorded::new(hits());
    let mut state = GlobalSearchState::new("global", source.clone());

    let foreign = update("field:$search.orders.term", json!("ada"));
    assert_eq!(
        state.handle_event(&foreign, &Viewer::anonymous()).await,
        SearchEvent::Ignored
    );
    assert_eq!(source.calls.load(Ordering::SeqCst), 0);
    assert_eq!(state.term(), "");

    let own = update("field:$search.global.term", json!("ada"));
    assert_eq!(
        state.handle_event(&own, &Viewer::anonymous()).await,
        SearchEvent::Reload
    );
    assert_eq!(state.term(), "ada");
    assert_eq!(source.calls.load(Ordering::SeqCst), 1);

    let repeat = update("field:$search.global.term", json!("ada"));
    assert_eq!(
        state.handle_event(&repeat, &Viewer::anonymous()).await,
        SearchEvent::Unchanged
    );
    assert_eq!(source.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn terms_below_the_minimum_length_never_reach_the_source() {
    let source = Recorded::new(hits());
    let mut state = GlobalSearchState::new("global", source.clone()).min_length(3);

    let typed = update("field:$search.global.term", json!("ad"));
    assert_eq!(
        state.handle_event(&typed, &Viewer::anonymous()).await,
        SearchEvent::Reload
    );
    assert_eq!(source.calls.load(Ordering::SeqCst), 0);
    assert!(state.results().is_empty());

    let typed = update("field:$search.global.term", json!("ada"));
    state.handle_event(&typed, &Viewer::anonymous()).await;
    assert_eq!(
        source.terms.lock().unwrap().clone(),
        vec!["ada".to_string()]
    );
}

#[tokio::test]
async fn overlong_terms_are_cut_to_the_table_search_limit_before_the_source_sees_them() {
    let source = Recorded::new(hits());
    let mut state = GlobalSearchState::new("global", source.clone());
    let long = "搜".repeat(MAX_SEARCH_CHARS + 50);

    let typed = update("field:$search.global.term", json!(long));
    state.handle_event(&typed, &Viewer::anonymous()).await;
    assert_eq!(state.term().chars().count(), MAX_SEARCH_CHARS);
    assert_eq!(
        source.terms.lock().unwrap()[0].chars().count(),
        MAX_SEARCH_CHARS
    );

    let again = update("field:$search.global.term", json!(long));
    assert_eq!(
        state.handle_event(&again, &Viewer::anonymous()).await,
        SearchEvent::Unchanged
    );

    state.set_term(long);
    assert_eq!(state.term().chars().count(), MAX_SEARCH_CHARS);
}

#[tokio::test]
async fn results_are_grouped_in_arrival_order_and_carry_keyboard_indexes() {
    let mut state = GlobalSearchState::new("global", Recorded::new(hits()));
    state.set_term("ada");
    state.load(&Viewer::anonymous()).await;

    let html = GlobalSearch::make(&state).render_to_string();
    let grace = html.find("Grace").expect("second person");
    let orders = html.find("Order 12").expect("order hit");
    assert!(grace < orders, "same group stays together");
    assert_eq!(html.matches("kxed-global-search-group\"").count(), 2);
    assert_eq!(html.matches("role=\"option\"").count(), 3);
    for index in 0..3 {
        assert!(html.contains(&format!("x-bind:data-kxed-active=\"active==={index}\"")));
    }
    assert!(html.contains("href=\"/orders/12\""));
    assert!(html.contains("x-data=\"kxedSearch({open: true})\""));
    assert!(html.contains("x-on:focusout=\"focusOut($event)\""));
}

#[tokio::test]
async fn a_failed_group_reports_in_place_and_leaves_the_other_groups_navigable() {
    let mut results = hits();
    results.insert(
        1,
        SearchResult::failed("Orders", "Orders could not be searched"),
    );
    let mut state = GlobalSearchState::new("global", Recorded::new(results));
    state.set_term("ada");
    state.load(&Viewer::anonymous()).await;

    let html = GlobalSearch::make(&state).render_to_string();
    let orders = html.find(">Orders<").expect("failed group keeps its label");
    let failure = html
        .find("Orders could not be searched")
        .expect("group error");
    assert!(orders < failure && failure < html.find("Order 12").expect("same group hit"));
    assert_eq!(html.matches("role=\"alert\"").count(), 1);
    assert_eq!(html.matches("role=\"option\"").count(), 3);
    assert!(html.contains("x-bind:data-kxed-active=\"active===2\""));
    assert!(!html.contains("active===3"));
}

#[tokio::test]
async fn a_source_notice_replaces_the_empty_line_and_is_not_selectable() {
    let notice = SearchResult::notice("Nothing found. You can search: Products");
    let mut state = GlobalSearchState::new("global", Recorded::new(vec![notice]));
    state.set_term("ada");
    state.load(&Viewer::anonymous()).await;

    let html = GlobalSearch::make(&state).render_to_string();
    assert!(
        html.contains("Nothing found. You can search: Products"),
        "{html}"
    );
    assert!(html.contains("kxed-global-search-empty"), "{html}");
    assert_eq!(html.matches("role=\"option\"").count(), 0, "{html}");
    assert!(!html.contains("role=\"alert\""), "{html}");
}

#[tokio::test]
async fn a_failed_search_keeps_the_previous_results_and_reports_the_error() {
    let source = Arc::new(Flaky {
        served: AtomicUsize::new(0),
    });
    let mut state = GlobalSearchState::new("global", source);
    state.set_term("ada");
    state.load(&Viewer::anonymous()).await;
    assert_eq!(state.results().len(), 1);

    state.set_term("adam");
    state.load(&Viewer::anonymous()).await;
    assert_eq!(state.results().len(), 1);
    assert_eq!(
        state.status().error().map(GlobalSearchError::message),
        Some("upstream unavailable")
    );

    let html = GlobalSearch::make(&state).render_to_string();
    assert!(html.contains("upstream unavailable"));
    assert!(html.contains("role=\"alert\""));
}

#[tokio::test]
async fn an_empty_result_set_says_so_and_a_short_term_asks_for_more() {
    let mut state = GlobalSearchState::new("global", Recorded::new(Vec::new()));
    state.set_term("ada");
    state.load(&Viewer::anonymous()).await;
    assert!(
        GlobalSearch::make(&state)
            .empty_message("Nothing here")
            .render_to_string()
            .contains("Nothing here")
    );

    let mut short = GlobalSearchState::new("global", Recorded::new(hits()));
    short.set_term("a");
    short.load(&Viewer::anonymous()).await;
    assert!(
        GlobalSearch::make(&short)
            .hint_message("Keep going")
            .render_to_string()
            .contains("Keep going")
    );
}

/// 取数只发生在 event 里。反复渲染同一份状态，数据源一次都不该被碰到；一旦把 load 挪进 render，这个计数就会跟着渲染次数一起涨。
#[tokio::test]
async fn rendering_never_reaches_the_search_source() {
    let source = Recorded::new(hits());
    let mut state = GlobalSearchState::new("global", source.clone());

    for _ in 0..3 {
        assert!(
            GlobalSearch::make(&state)
                .render_to_string()
                .contains("role=\"combobox\"")
        );
    }
    assert_eq!(source.calls.load(Ordering::SeqCst), 0);

    let typed = update("field:$search.global.term", json!("ada"));
    assert_eq!(
        state.handle_event(&typed, &Viewer::anonymous()).await,
        SearchEvent::Reload
    );
    assert_eq!(source.calls.load(Ordering::SeqCst), 1);

    for _ in 0..3 {
        assert!(
            GlobalSearch::make(&state)
                .render_to_string()
                .contains("/people/ada")
        );
    }
    assert_eq!(source.calls.load(Ordering::SeqCst), 1);
}

/// 面板的键盘面：上下移动只改本地高亮，回车点开当前项，Escape 收起面板；三条都由 `kxedSearch` 组件在浏览器里完成，没有一条回传服务端。
#[tokio::test]
async fn the_result_panel_carries_a_complete_keyboard_surface() {
    let mut state = GlobalSearchState::new("global", Recorded::new(hits()));
    state.set_term("ada");
    state.load(&Viewer::anonymous()).await;
    let html = GlobalSearch::make(&state).render_to_string();

    assert!(html.contains("x-on:keydown.arrow-down.prevent=\"next()\""));
    assert!(html.contains("x-on:keydown.arrow-up.prevent=\"previous()\""));
    assert!(html.contains("x-on:keydown.enter.prevent=\"activate()\""));
    assert!(html.contains("x-on:input=\"reset()\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("x-on:keydown.escape=\"escape($event)\""));
    assert!(html.contains("role=\"listbox\""));
    let panel = &html[html.find("role=\"listbox\"").unwrap()..];
    assert!(panel.contains("x-transition:enter=\"kxed-motion-pop-enter\""));
    assert!(panel.contains("x-transition:leave=\"kxed-motion-pop-leave\""));
    assert!(html.contains("aria-autocomplete=\"list\""));
    assert!(html.contains("aria-controls=\"kxed-search-global-panel\""));
    assert!(html.contains("x-bind:aria-expanded=\"open\""));
    assert_eq!(html.matches("x-bind:aria-selected=").count(), 3);
    // 键盘选中只是本地高亮，不该产生任何回传目标。
    assert!(!html.contains("data-livecell-click"));
}
