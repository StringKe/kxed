use super::{Group, Tab, Tabs};
use crate::{Schema, TextInput};

#[test]
fn group_keeps_schema_nodes_and_visibility_until_render() {
    let visible = Group::make()
        .schema(Schema::new().component(TextInput::make("name").required()))
        .render()
        .into_string();
    assert!(visible.contains("class=\"kxed-group\""));
    assert!(visible.contains("name=\"name\""));
    assert_eq!(Group::make().visible(false).render().as_str(), "");
}

#[test]
fn tabs_render_accessible_alpine_local_state_without_server_binding() {
    let html = Tabs::make("account tabs")
        .active(1)
        .tabs([
            Tab::make("Profile").schema(Schema::new().component(TextInput::make("name"))),
            Tab::make("Security").schema(Schema::new().component(TextInput::make("password"))),
        ])
        .render()
        .into_string();
    assert!(html.contains("x-data=\"{active:1}\""));
    assert!(html.contains("role=\"tablist\""));
    assert!(html.contains("id=\"account_tabs-tab-1\""));
    assert!(html.contains("aria-selected=\"true\""));
    assert!(html.contains("x-on:click=\"active = 0\""));
    assert!(html.contains("x-cloak=\"\""));
}

#[test]
fn wizard_emits_owned_step_calls_and_renders_the_active_schema() {
    let html = crate::Wizard::make("onboarding")
        .steps([
            crate::Step::make("Profile")
                .schema(crate::Schema::new().component(TextInput::make("name"))),
            crate::Step::make("Team")
                .schema(crate::Schema::new().component(TextInput::make("role"))),
        ])
        .render()
        .into_string();
    assert!(html.contains("class=\"kxed-wizard\""));
    assert!(html.contains("data-livewire-click=\"$field.next\""));
    assert!(html.contains("name=\"name\""));
    assert!(!html.contains("name=\"role\""));
}
