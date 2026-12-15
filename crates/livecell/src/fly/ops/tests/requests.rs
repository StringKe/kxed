use crate::fly::ops::RequestsResource;
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::Language;

#[test]
fn no_requests_render_their_own_empty_state() {
    let zh = Language::parse("zh-CN").unwrap();
    assert_eq!(
        RequestsResource::empty_heading(&Language::default()).as_deref(),
        Some("No requests yet")
    );
    assert_eq!(
        RequestsResource::empty_heading(&zh).as_deref(),
        Some("还没有请求记录")
    );
    let description = RequestsResource::empty_description(&zh).expect("a description");
    assert!(
        description.contains("本进程最近处理的业务请求"),
        "{description}"
    );
}

#[test]
fn the_page_declares_its_request_procedures() {
    let slots = RequestsResource::procedures().expect("requests declare procedures");
    assert_eq!(slots.access, Some("ops.requests.access"));
    assert_eq!(slots.list, Some("ops.requests.list"));
    assert_eq!(slots.find, Some("ops.requests.find"));
    assert_eq!(slots.create, None);
    assert_eq!(slots.update, None);
    assert_eq!(slots.delete, None);
}

#[test]
fn requests_resource_is_constructible_as_pure_caller() {
    let _ = RequestsResource::new();
}

/// 详情与列表的失败种类由 procedure 转回来，页面按同一口径显示。
#[test]
fn a_missing_request_surfaces_as_not_found() {
    let error = ResourceError::operation(crate::fly::ResourceErrorKind::NotFound);
    assert!(error.is_not_found());
}

#[test]
fn requests_table_defaults_to_started_at_desc_and_declares_sortable_columns() {
    use crate::sdui::{MemoryRecords, TableSort, TableState};

    let defaults = RequestsResource::table_defaults();
    assert!(defaults.uses_cursor());
    assert_eq!(defaults.sort(), Some(&TableSort::descending("started_at")));

    let state = TableState::new("requests", MemoryRecords::new([]));
    let caps = RequestsResource::table(&state).capabilities();
    for col in [
        "started_at",
        "elapsed_ms",
        "statement_count",
        "statement_elapsed_ms",
    ] {
        assert!(caps.allows_sort(col), "{col} must be sortable");
    }
}

#[tokio::test]
async fn requests_table_is_refreshable_and_csp_compliant() {
    use crate::fly::strip_kx_anchors;
    use crate::sdui::{ClosureCtx, MemoryRecords, RenderCtx, SchemaComponentExt, TableState};

    let mut state = TableState::new("requests", MemoryRecords::new([]));
    state.load().await;
    let zh = Language::parse("zh-CN").unwrap();
    let page_lang = RenderCtx::new("p", 0).with_locale(zh.locale(), zh.catalog());
    let ctx = ClosureCtx::empty().with_page_language(page_lang);
    let html = strip_kx_anchors(&RequestsResource::table(&state).render_schema_to_string(&ctx));
    assert!(html.contains(&state.reload_action()), "{html}");
    assert!(html.contains(">刷新</button>"), "{html}");
    super::assert_csp_subset(&html);
}
