use crate::layouts::{tab_url_key, Tab, Tabs};
use crate::{Schema, TextInput};

fn account_tabs() -> Tabs {
    Tabs::make("account tabs").tabs([
        Tab::make("Profile")
            .slug("profile")
            .schema(Schema::new().component(TextInput::make("name"))),
        Tab::make("Security")
            .slug("security")
            .schema(Schema::new().component(TextInput::make("password"))),
    ])
}

#[test]
fn tabs_render_accessible_alpine_local_state_without_server_binding() {
    let html = account_tabs().active(1).render().into_string();
    assert!(html.contains("x-data=\"{active:1}\""));
    assert!(html.contains("role=\"tablist\""));
    assert!(html.contains("id=\"account_tabs-tab-1\""));
    assert!(html.contains("aria-selected=\"true\""));
    assert!(html.contains("x-on:click=\"active = 0\""));
    assert!(html.contains("x-cloak=\"\""));
    assert!(!html.contains("data-livewire-navigate"));
}

#[test]
fn persisted_tabs_move_the_active_tab_into_a_shareable_address() {
    let html = account_tabs()
        .persist_tab()
        .location("/settings", Some("?page=2"))
        .render()
        .into_string();
    assert!(html.contains("href=\"/settings?page=2&amp;account_tabs_tab=profile\""));
    assert!(html.contains("href=\"/settings?page=2&amp;account_tabs_tab=security\""));
    assert!(html.contains("data-livewire-navigate=\"\""));
    assert!(!html.contains("{active:"));
    assert!(!html.contains("x-show"));
    assert!(!html.contains("x-cloak"));
    assert_eq!(tab_url_key("account tabs"), "account_tabs_tab");
}

#[test]
fn persisted_tabs_read_the_active_tab_back_from_the_address() {
    let html = account_tabs()
        .persist_tab()
        .location("/settings", Some("account_tabs_tab=security"))
        .render()
        .into_string();
    let selected = html
        .split("<a ")
        .filter(|anchor| anchor.contains("aria-selected=\"true\""))
        .count();
    assert_eq!(selected, 1);
    assert!(html.contains("id=\"account_tabs-tab-1\" class=\"kxed-tab kxed-tab-link\""));
    assert!(html.contains("id=\"account_tabs-panel-0\" class=\"kxed-tab-panel\" hidden"));
    assert!(html.contains("name=\"password\""));
}

#[test]
fn unknown_or_disabled_tabs_fall_back_without_dropping_other_query_keys() {
    let html = Tabs::make("filters")
        .persist_tab()
        .location("/inbox", Some("q=alpha&filters_tab=nope"))
        .tabs([Tab::make("All"), Tab::make("Archived").disabled()])
        .render()
        .into_string();
    assert!(html.contains("href=\"/inbox?q=alpha&amp;filters_tab=0\""));
    assert!(html.contains("id=\"filters-tab-0\" class=\"kxed-tab kxed-tab-link\""));
    assert!(html.contains("<button id=\"filters-tab-1\" class=\"kxed-tab\""));
    assert!(html.contains(" disabled"));
}
