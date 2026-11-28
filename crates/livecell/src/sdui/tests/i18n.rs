//! 内置文案按 page 的 locale 渲染：同一组件在 zh-CN 与 en 下分别输出中文与英文。

use crate::sdui::table::MemoryRecords;
use crate::sdui::{
    ClosureCtx, List, ListState, Locale, Pagination, PaginationState, RenderCtx, SchemaRender,
};
use serde_json::json;
use std::sync::Arc;

fn people(count: usize) -> Arc<MemoryRecords> {
    Arc::new(MemoryRecords::new(
        (1..=count).map(|id| json!({"id": id, "name": format!("User {id}")})),
    ))
}

async fn loaded(count: usize) -> ListState {
    let mut state = ListState::new("people", people(count));
    state.read_location("/people", None);
    state.load().await;
    state
}

fn list(state: &ListState) -> List {
    List::make(state).title(|ctx: &ClosureCtx<'_>| crate::sdui::cell_text(ctx.get("name")))
}

fn pagination() -> Pagination {
    let state = PaginationState::new("orders")
        .with_per_page(10)
        .per_page_options([10, 20])
        .with_total(95);
    Pagination::make(&state).with_total_count()
}

fn render_in(tag: &str, component: impl crate::sdui::SchemaComponent) -> String {
    let locale = Locale::parse(tag).unwrap();
    RenderCtx::new("page", 0)
        .with_locale(&locale, None)
        .render(component)
        .into_string()
}

#[tokio::test]
async fn list_renders_its_states_and_paging_in_the_page_locale() {
    let paged = loaded(60).await;
    let empty = loaded(0).await;
    let pending = ListState::new("people", people(1));

    let zh = render_in("zh-CN", list(&paged));
    assert!(zh.contains("aria-label=\"分页\""), "{zh}");
    assert!(zh.contains("下一页"), "{zh}");
    assert!(!zh.contains("Next"), "{zh}");
    assert!(render_in("zh-CN", list(&empty)).contains("暂无记录"));
    assert!(render_in("zh-CN", list(&pending)).contains("加载中"));

    let en = render_in("en", list(&paged));
    assert!(en.contains("aria-label=\"Pagination\""), "{en}");
    assert!(en.contains("Next"), "{en}");
    assert!(render_in("en", list(&empty)).contains("No records"));
    assert!(render_in("en", list(&pending)).contains("Loading"));
}

#[test]
fn pagination_renders_labels_total_and_page_size_in_the_page_locale() {
    let zh = render_in("zh-CN", pagination());
    assert!(zh.contains("aria-label=\"分页\""), "{zh}");
    assert!(zh.contains("aria-label=\"下一页\""), "{zh}");
    assert!(zh.contains("第 1-10 条，共 95 条"), "{zh}");
    assert!(zh.contains("10 条/页"), "{zh}");
    assert!(!zh.contains("Next page"), "{zh}");

    let en = render_in("en", pagination());
    assert!(en.contains("aria-label=\"Next page\""), "{en}");
    assert!(en.contains("1-10 of 95"), "{en}");
    assert!(en.contains("10 / page"), "{en}");
}

#[test]
fn explicit_texts_win_over_the_catalog() {
    let html = render_in("zh-CN", pagination().label("Orders pages"));
    assert!(html.contains("aria-label=\"Orders pages\""), "{html}");
    assert!(html.contains("下一页"), "{html}");
}
