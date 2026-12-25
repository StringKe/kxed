//! 翻页与加载更多：链接地址、从地址重建的进度、进度上限与其他键的保留。

use super::{loaded, people, people_list};
use crate::sdui::list::{ListState, MAX_MORE_PAGES};
use crate::sdui::table::TableQuery;

fn paged() -> ListState {
    ListState::new("people", people(35)).with_defaults(TableQuery::new().with_per_page(10))
}

#[tokio::test]
async fn page_mode_links_previous_and_next_and_keeps_foreign_keys() {
    let state = loaded(paged(), Some("tab=a&people_page=2")).await;
    let html = people_list(&state).render_to_string();

    assert_eq!(state.records().len(), 10);
    assert_eq!(state.records()[0].key(), "11");
    assert_eq!(state.total_pages(), Some(4));
    assert!(html.contains("<nav class=\"kxed-pagination kxed-pagination-simple kxed-list-pagination\" aria-label=\"Pagination\" data-kxed-size=\"xs\""), "{html}");
    assert!(html.contains("<a class=\"kxed-pagination-item\" aria-label=\"Previous\" data-livecell-navigate=\"\" href=\"/people?tab=a\" rel=\"prev\""));
    assert!(html.contains("href=\"/people?tab=a&amp;people_page=3\" rel=\"next\""));
    assert!(html.contains(
        "<span class=\"kxed-pagination-simple-pager\" aria-current=\"page\"><!--kx:t-->2 / 4<!--/kx:t--></span>"
    ));
}

#[tokio::test]
async fn the_last_page_disables_next_as_a_focusable_button() {
    let state = loaded(paged(), Some("people_page=4")).await;
    let html = people_list(&state).render_to_string();

    assert_eq!(state.records().len(), 5);
    assert!(state.next_url().is_none());
    assert!(
        html.split(
            "<button class=\"kxed-pagination-item\" aria-label=\"Next\" disabled type=\"button\""
        )
        .skip(1)
        .any(|rest| rest.split_once('>').is_some_and(|(_, after)| {
            after.starts_with("<!--kx:t--><span class=\"kxed-pagination-icon\" aria-hidden=\"true\" data-icon=\"next\"></span><!--/kx:t--></button>")
        })),
        "{html}"
    );
}

#[tokio::test]
async fn a_page_past_the_last_one_falls_back_to_the_last_page() {
    let state = loaded(paged(), Some("people_page=9")).await;

    assert_eq!(state.query().page(), 4);
    assert_eq!(state.records().len(), 5);
    assert_eq!(state.records()[0].key(), "31");

    let load_more = loaded(paged().load_more(), Some("people_page=9&people_more=10")).await;
    assert_eq!(load_more.query().page(), 4);
    assert_eq!(load_more.records().len(), 5);
    assert!(load_more.more_url().is_none());

    let empty = loaded(ListState::new("people", people(0)), Some("people_page=3")).await;
    assert_eq!(empty.query().page(), 1);
    assert!(empty.records().is_empty());
}

#[tokio::test]
async fn load_more_appends_pages_recorded_in_the_address() {
    let first = loaded(paged().load_more(), None).await;
    assert_eq!(first.records().len(), 10);
    assert_eq!(first.more_url().as_deref(), Some("/people?people_more=2"));
    let html = people_list(&first).render_to_string();
    assert!(html.contains("class=\"kxed-list-more\""));
    assert!(html.contains("<!--kx:t-->Load more<!--/kx:t--></a>"));
    assert!(!html.contains("kxed-list-pagination"));

    let second = loaded(paged().load_more(), Some("people_more=2")).await;
    assert_eq!(second.records().len(), 20);
    assert_eq!(second.records()[19].key(), "20");
    assert_eq!(second.more_url().as_deref(), Some("/people?people_more=3"));
    assert_eq!(second.current_url(), "/people?people_more=2");

    let all = loaded(paged().load_more(), Some("people_more=4")).await;
    assert_eq!(all.records().len(), 35);
    assert!(all.more_url().is_none());
    assert!(
        !people_list(&all)
            .render_to_string()
            .contains("kxed-list-more")
    );
}

#[tokio::test]
async fn load_more_progress_is_clamped_and_hands_over_to_the_next_page() {
    let big = ListState::new("people", people(500))
        .with_defaults(TableQuery::new().with_per_page(5))
        .load_more();
    let clamped = loaded(big.clone(), Some("people_more=999")).await;
    assert_eq!(clamped.records().len(), (MAX_MORE_PAGES * 5) as usize);
    let jump = format!("/people?people_page={}", MAX_MORE_PAGES + 1);
    assert_eq!(clamped.more_url().as_deref(), Some(jump.as_str()));

    let tampered = loaded(big, Some("people_page=3&people_more=1")).await;
    assert_eq!(tampered.records()[0].key(), "11");
    assert_eq!(tampered.records().len(), 5);
}
