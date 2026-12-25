use super::{call, orders, update};
use crate::sdui::pagination::{PaginationEvent, PaginationState};
use serde_json::json;

#[test]
fn page_calls_move_the_page_and_are_clamped_at_apply_time() {
    let mut state = orders();
    assert_eq!(state.total_pages(), 10);
    assert_eq!(state.page_action(), "$pagination.orders.$page");

    assert_eq!(
        state.apply(&call("$pagination.orders.$page", vec![json!(3)])),
        PaginationEvent::Changed
    );
    assert_eq!(state.page(), 3);
    assert_eq!(state.offset(), 20);
    assert_eq!(state.range(), (21, 30));

    assert_eq!(
        state.apply(&call("$pagination.orders.$page", vec![json!(3)])),
        PaginationEvent::Unchanged
    );
    assert_eq!(
        state.apply(&call("$pagination.orders.$page", vec![json!("99")])),
        PaginationEvent::Changed
    );
    assert_eq!(state.page(), 10);
    assert_eq!(state.range(), (91, 95));
    assert_eq!(
        state.apply(&call("$pagination.orders.$page", vec![json!(0)])),
        PaginationEvent::Changed
    );
    assert_eq!(state.page(), 1);
    assert_eq!(
        state.apply(&call("$pagination.orders.$page", vec![json!("x")])),
        PaginationEvent::Unchanged
    );
    assert_eq!(
        state.apply(&call("$pagination.orders.$page", Vec::new())),
        PaginationEvent::Unchanged
    );
    assert_eq!(state.page(), 1);
}

#[test]
fn per_page_changes_keep_the_page_until_it_runs_past_the_end() {
    let mut state = orders().with_page(3);
    let target = state.per_page_target();
    assert_eq!(target, "field:$pagination.orders.per_page");

    assert_eq!(
        state.apply(&update(&target, json!("20"))),
        PaginationEvent::Changed
    );
    assert_eq!(
        (state.page(), state.per_page(), state.total_pages()),
        (3, 20, 5)
    );

    state.set_page(5);
    assert_eq!(
        state.apply(&update(&target, json!(50))),
        PaginationEvent::Changed
    );
    assert_eq!(
        (state.page(), state.per_page(), state.total_pages()),
        (2, 50, 2)
    );
    assert_eq!(state.range(), (51, 95));

    assert_eq!(
        state.apply(&update(&target, json!(7))),
        PaginationEvent::Unchanged
    );
    assert_eq!(
        state.apply(&update(&target, json!(50))),
        PaginationEvent::Unchanged
    );
    assert_eq!(state.per_page(), 50);
}

#[test]
fn a_smaller_total_pulls_the_page_back_to_the_last_page() {
    let mut state = orders().with_page(9);
    assert!(state.set_total(42));
    assert_eq!((state.page(), state.total_pages()), (5, 5));
    assert!(!state.set_total(42));
    assert!(state.set_total(0));
    assert_eq!(
        (state.page(), state.total_pages(), state.range()),
        (1, 1, (0, 0))
    );
}

#[test]
fn field_writes_to_the_page_are_accepted_and_foreign_targets_are_ignored() {
    let mut state = orders();
    assert_eq!(
        state.apply(&update("field:$pagination.orders.page", json!("4"))),
        PaginationEvent::Changed
    );
    assert_eq!(state.page(), 4);

    for event in [
        call("$pagination.orders_archive.$page", vec![json!(2)]),
        call("$pagination.orders.$other", vec![json!(2)]),
        update("field:$pagination.orders_archive.page", json!(2)),
        update("field:$pagination.orders.search", json!("x")),
        update("field:$table.orders.page", json!(2)),
    ] {
        assert_eq!(
            state.apply(&event),
            PaginationEvent::Ignored,
            "{}",
            event.target
        );
    }
    assert_eq!(state.page(), 4);
}

#[test]
fn a_disabled_pagination_accepts_no_page_changes() {
    let mut state = orders().disable();
    let target = state.per_page_target();
    assert_eq!(
        state.apply(&call("$pagination.orders.$page", vec![json!(2)])),
        PaginationEvent::Unchanged
    );
    assert_eq!(
        state.apply(&update(&target, json!(20))),
        PaginationEvent::Unchanged
    );
    assert_eq!((state.page(), state.per_page()), (1, 10));

    state.set_disabled(false);
    assert!(
        state
            .apply(&call("$pagination.orders.$page", vec![json!(2)]))
            .is_changed()
    );
}

#[test]
fn the_address_round_trips_page_and_per_page_and_keeps_foreign_keys() {
    let mut state = orders().with_url();
    state.read_location("/orders", Some("?tab=a&orders_page=3&orders_per_page=20"));
    assert_eq!((state.page(), state.per_page()), (3, 20));
    assert_eq!(
        state.current_url(),
        "/orders?tab=a&orders_page=3&orders_per_page=20"
    );
    assert_eq!(state.page_url(1), "/orders?tab=a&orders_per_page=20");
    assert_eq!(state.url_for(2, 10), "/orders?tab=a&orders_page=2");

    state.read_location("/orders", Some("orders_page=99&orders_per_page=7"));
    assert_eq!((state.page(), state.per_page()), (10, 10));
    state.read_location("/orders", None);
    assert_eq!((state.page(), state.per_page()), (1, 10));
    assert_eq!(state.current_url(), "/orders");

    let mut unknown = PaginationState::new("2024 orders").with_url();
    assert_eq!(unknown.name(), "_2024_orders");
    unknown.read_location("/o", Some("_2024_orders_page=6"));
    assert_eq!((unknown.page(), unknown.total_pages()), (6, 6));
    assert_eq!(unknown.field_path("page"), "$pagination._2024_orders.page");
}
