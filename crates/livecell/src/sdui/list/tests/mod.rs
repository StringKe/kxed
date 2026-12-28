//! List 合同：列表项与卡片的 DOM、四种状态的区分、翻页与加载更多的 URL 往返、选择集合的 store 往返。

mod action_bar;
mod paging;
mod selection;

use super::{List, ListState, ListTexts};
use crate::sdui::schema::{SchemaComponent, SchemaComponentExt, SchemaNode};
use crate::sdui::table::{MemoryRecords, RecordError, RecordPage, record_loader};
use crate::sdui::{Action, ClosureCtx, RenderOperation, RenderSink, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn people(count: usize) -> Arc<MemoryRecords> {
    Arc::new(MemoryRecords::new((1..=count).map(
        |id| json!({"id": id, "name": format!("User {id}"), "role": "admin"}),
    )))
}

async fn loaded(state: ListState, location: Option<&str>) -> ListState {
    let mut state = state;
    state.read_location("/people", location);
    state.load().await;
    state
}

fn people_list(state: &ListState) -> List {
    List::make(state)
        .label("People")
        .title(|ctx: &ClosureCtx<'_>| crate::sdui::cell_text(ctx.get("name")))
        .description(|ctx: &ClosureCtx<'_>| crate::sdui::cell_text(ctx.get("role")))
}

fn render_with(list: &List, store: &Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, store, &viewer, RenderOperation::Event, false);
    list.render_schema_to_string(&ctx)
}

#[tokio::test]
async fn ready_items_carry_avatar_title_description_extra_and_actions() {
    let state = loaded(ListState::new("people", people(2)), None).await;
    struct IdAvatar;
    impl SchemaComponent for IdAvatar {
        fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf
                .push_escaped(&crate::sdui::cell_text(ctx.get("id")));
        }
    }
    let html = people_list(&state)
        .avatar(IdAvatar)
        .url(|ctx: &ClosureCtx<'_>| format!("/people/{}", crate::sdui::cell_text(ctx.get("id"))))
        .extra(SchemaNode::view("extra"))
        .actions([Action::make("open").label("Open")])
        .render_to_string();

    assert!(html.contains("data-list-state=\"ready\""));
    assert!(html.contains("<ul class=\"kxed-list\" aria-label=\"People\" data-density=\"middle\""));
    assert!(html.contains("<li class=\"kxed-list-item\" data-livecell-key=\"1\""));
    assert!(html.contains("<div class=\"kxed-list-avatar\"><!--kx:t-->1<!--/kx:t--></div>"));
    assert!(html.contains("href=\"/people/2\""));
    assert!(html.contains("<!--kx:t-->User 2<!--/kx:t--></a>"));
    assert!(
        html.contains("<div class=\"kxed-list-description\"><!--kx:t-->admin<!--/kx:t--></div>")
    );
    assert!(html.contains("<div class=\"kxed-list-extra\"><!--kx:t-->extra<!--/kx:t--></div>"));
    assert_eq!(html.matches("class=\"kxed-list-actions\"").count(), 2);
    assert!(!html.contains("kxed-list-select"));
}

#[tokio::test]
async fn unsafe_title_links_fall_back_to_text_and_values_are_escaped() {
    let source = Arc::new(MemoryRecords::new([
        json!({"id": 1, "name": "<script>x</script>"}),
    ]));
    let state = loaded(ListState::new("people", source), None).await;
    let html = people_list(&state)
        .url("javascript:alert(1)")
        .render_to_string();

    assert!(!html.contains("javascript:"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;"));
}

#[tokio::test]
async fn grid_mode_writes_breakpoint_columns_and_renders_cards() {
    let state = loaded(ListState::new("people", people(3)), None).await;
    let html = people_list(&state)
        .grid(1u8)
        .grid_md(3u8)
        .render_to_string();

    assert!(html.contains("class=\"kxed-list kxed-list-grid\""));
    assert!(html.contains("style=\"--kxed-cols:1;--kxed-cols-md:3\""));
    assert_eq!(
        html.matches("class=\"kxed-list-item kxed-list-card\"")
            .count(),
        3
    );
}

#[test]
fn a_list_that_has_not_loaded_yet_shows_a_busy_status_instead_of_the_empty_state() {
    let state = ListState::new("people", people(2));
    let html = people_list(&state).render_to_string();

    assert!(html.contains("data-list-state=\"loading\""));
    assert!(html.contains("class=\"kxed-list-state kxed-list-loading\" role=\"status\""));
    assert!(html.contains("aria-busy=\"true\""));
    assert!(!html.contains("No records"));
    assert!(!html.contains("<ul"));
}

#[tokio::test]
async fn an_empty_result_is_a_plain_empty_state_with_optional_guidance() {
    let state = loaded(ListState::new("people", people(0)), None).await;
    let texts = ListTexts {
        empty_description: Some(crate::sdui::Closure::value("Invite someone".to_string())),
        ..ListTexts::default()
    };
    let html = people_list(&state)
        .texts(texts)
        .empty_actions([Action::make("invite").label("Invite")])
        .render_to_string();

    assert!(html.contains("data-list-state=\"empty\""));
    assert!(html.contains("class=\"kxed-list-state kxed-list-empty\""));
    assert!(html.contains("No records"));
    assert!(html.contains("Invite someone"));
    assert!(html.contains(">Invite<"));
    assert!(!html.contains("role=\"alert\""));
    assert!(!html.contains("role=\"status\""));
}

#[tokio::test]
async fn a_retryable_failure_is_an_alert_with_a_retry_link_to_the_same_address() {
    let source = record_loader(|_query| async {
        Err::<RecordPage, _>(RecordError::new("Service unavailable"))
    });
    let state = loaded(ListState::new("people", source), Some("people_page=2")).await;
    let html = people_list(&state).render_to_string();

    assert!(html.contains("data-list-state=\"error\""));
    assert!(html.contains("class=\"kxed-list-state kxed-list-error\" role=\"alert\""));
    assert!(html.contains("Service unavailable"));
    assert!(html.contains("href=\"/people?people_page=2\""));
    assert!(html.contains("<!--kx:t-->Retry<!--/kx:t--></a>"));

    let permanent = record_loader(|_query| async {
        Err::<RecordPage, _>(RecordError::permanent("Bad filter"))
    });
    let state = loaded(ListState::new("people", permanent), None).await;
    let html = people_list(&state).render_to_string();
    assert!(html.contains("Bad filter"));
    assert!(!html.contains("Retry</a>") && !html.contains("<!--kx:t-->Retry<!--/kx:t--></a>"));
}

#[tokio::test]
async fn a_forbidden_list_never_calls_the_source_and_shows_no_records_or_retry() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let source = record_loader(move |_query| {
        counter.fetch_add(1, Ordering::SeqCst);
        async { Ok(RecordPage::default()) }
    });
    let mut state = ListState::new("people", source);
    state.read_location("/people", None);
    state.forbid("");
    state.load().await;
    let html = people_list(&state).selectable().render_to_string();

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(html.contains("data-list-state=\"forbidden\""));
    assert!(html.contains("class=\"kxed-list-state kxed-list-forbidden\""));
    assert!(html.contains("You do not have permission to view this list"));
    assert!(!html.contains("role=\"alert\""));
    assert!(!html.contains("Retry"));
    assert!(!html.contains("kxed-list-toolbar"));

    state.forbid("Ask an owner for access");
    let forbidden_html = people_list(&state).render_to_string();
    assert!(forbidden_html.contains("Ask an owner for access"));
    assert!(
        forbidden_html.contains("class=\"kxed-list-state kxed-list-forbidden\" role=\"status\"")
    );
}
