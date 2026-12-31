use super::super::GridDirection;
use super::render;
use crate::sdui::{
    Checkbox, CheckboxGroup, CheckboxList, CheckboxOption, Color, PreEscaped, Radio, RadioOption,
    Toggle, ToggleButtonOption, ToggleButtons,
};
use serde_json::json;

#[test]
fn radio_boolean_selects_the_value_a_toggle_wrote() {
    let html = render(
        json!({"agree": true}),
        Radio::make("agree").boolean_labels("Ja", "Nein"),
    );

    assert!(html.contains("Ja") && html.contains("Nein"), "{html}");
    assert!(
        html.contains(
            "data-livecell-bind=\"field:agree\" id=\"agree-0\" type=\"radio\" name=\"agree\" value=\"1\" data-livecell-value=\"boolean\" checked"
        ),
        "{html}"
    );
    assert!(
        !html.contains(
            "data-livecell-bind=\"field:agree\" id=\"agree-1\" type=\"radio\" name=\"agree\" value=\"0\" data-livecell-value=\"boolean\" checked"
        ),
        "{html}"
    );
}

#[test]
fn form_boolean_controls_agree_with_truthy_for_every_stored_shape() {
    for stored in [
        json!("yes"),
        json!(2),
        json!(1.0),
        json!("true"),
        json!("no"),
        json!(0),
        json!("off"),
    ] {
        let expected = crate::sdui::is_truthy(Some(&stored));
        let state = json!({"flag": stored});
        let toggle = render(state.clone(), Toggle::make("flag"));
        let checkbox = render(state.clone(), Checkbox::make("flag"));
        let radio = render(state, Radio::make("flag").boolean());
        assert_eq!(toggle.contains(" checked"), expected, "{stored}: {toggle}");
        assert_eq!(
            checkbox.contains(" checked"),
            expected,
            "{stored}: {checkbox}"
        );
        let selected = if expected { "1" } else { "0" };
        let index = if expected { 0 } else { 1 };
        assert!(
            radio.contains(&format!(
                "data-livecell-bind=\"field:flag\" id=\"flag-{index}\" type=\"radio\" name=\"flag\" value=\"{selected}\" data-livecell-value=\"boolean\" checked"
            )),
            "{stored}: {radio}"
        );
    }
}

#[test]
fn radio_columns_emit_grid_variables_and_the_requested_flow() {
    let html = render(
        json!({}),
        Radio::make("plan")
            .options([
                RadioOption::new("a", "A"),
                RadioOption::new("b", "B").description("Second"),
                RadioOption::new("c", "C"),
            ])
            .columns(2)
            .grid_direction(GridDirection::Column),
    );

    assert!(html.contains("kxed-options-grid"), "{html}");
    assert!(html.contains("--kxed-cols:2;--kxed-rows:2"), "{html}");
    assert!(html.contains("data-kxed-flow=\"column\""), "{html}");
    assert!(html.contains("kxed-option-stacked"), "{html}");
    assert!(html.contains("kxed-option-description"), "{html}");
}

#[test]
fn a_single_column_option_list_stays_free_of_grid_attributes() {
    let html = render(
        json!({}),
        Radio::make("plan").options([RadioOption::new("a", "A")]),
    );

    assert!(!html.contains("kxed-options-grid"), "{html}");
    assert!(!html.contains("--kxed-cols"), "{html}");
}

#[test]
fn responsive_option_columns_declare_rows_for_every_tier() {
    let html = render(
        json!({}),
        CheckboxList::make("roles")
            .options((0..6).map(|i| CheckboxOption::new(i.to_string(), "Role")))
            .columns_md(3),
    );

    assert!(
        html.contains("--kxed-cols:1;--kxed-rows:6;--kxed-cols-md:3;--kxed-rows-md:2"),
        "{html}"
    );
}

#[test]
fn checkbox_list_reserves_a_grid_row_for_the_search_box() {
    let html = render(
        json!({}),
        CheckboxList::make("roles")
            .options([
                CheckboxOption::new("a", "Ops").description("On call"),
                CheckboxOption::new("b", "Dev"),
            ])
            .columns(2)
            .searchable(),
    );

    assert!(html.contains("--kxed-cols:2;--kxed-rows:2"), "{html}");
    assert!(html.contains("kxed-option-description"), "{html}");
    assert!(html.contains("kxed-options-search"), "{html}");
}

#[test]
fn toggle_buttons_take_color_icon_and_tooltip_per_option_value() {
    let html = render(
        json!({}),
        ToggleButtons::make("state")
            .options([
                ToggleButtonOption::new("open", "Open"),
                ToggleButtonOption::new("shut", "Shut"),
            ])
            .colors([("open", Color::Success)])
            .icons([("open", PreEscaped("<svg></svg>".to_string()))])
            .tooltips([("open", "Currently open")])
            .hidden_button_labels()
            .grouped()
            .columns(2),
    );

    assert!(html.contains("kxed-color-success"), "{html}");
    assert!(html.contains("kxed-toggle-button-icon"), "{html}");
    assert!(!html.contains(" title="), "{html}");
    assert!(
        html.contains("<!--kx:b:3--><!--kx:t-->Currently open<!--/kx:t--><!--/kx:b:3--></span>"),
        "{html}"
    );
    assert!(
        html.contains("aria-describedby=\"kxed-tooltip-state-0-tooltip\""),
        "{html}"
    );
    assert_eq!(html.matches("role=\"tooltip\"").count(), 1, "{html}");
    assert!(html.contains("kxed-sr-only"), "{html}");
    assert!(html.contains("kxed-toggle-buttons-grouped"), "{html}");
    assert!(html.contains("--kxed-cols:2"), "{html}");
}

#[test]
fn toggle_buttons_boolean_normalises_a_stored_boolean_literal() {
    let html = render(
        json!({}),
        ToggleButtons::make("agree").boolean().value("true"),
    );

    assert!(
        html.contains(
            "data-livecell-bind=\"field:agree\" id=\"agree-0\" type=\"radio\" name=\"agree\" value=\"1\" data-livecell-value=\"boolean\" checked"
        ),
        "{html}"
    );
    assert!(html.contains("kxed-color-success"), "{html}");
    assert!(html.contains("kxed-color-danger"), "{html}");
}

#[test]
fn toggle_state_icons_follow_the_input_and_track_colors_become_custom_properties() {
    let html = render(
        json!({}),
        Toggle::make("alerts")
            .on_icon(PreEscaped("<svg></svg>".to_string()))
            .off_icon(PreEscaped("<svg></svg>".to_string()))
            .on_color(Color::Success)
            .off_color(Color::Gray),
    );

    assert!(
        html.contains("--kxed-toggle-on:var(--kxed-success)"),
        "{html}"
    );
    assert!(
        html.contains("--kxed-toggle-off:var(--kxed-muted)"),
        "{html}"
    );
    let input = html.find("role=\"switch\"").expect("toggle input renders");
    let on = html
        .find("class=\"kxed-toggle-on\"")
        .expect("on icon renders");
    let off = html
        .find("class=\"kxed-toggle-off\"")
        .expect("off icon renders");
    assert!(input < on && on < off, "{html}");
}

#[test]
fn a_toggle_without_state_decoration_renders_a_bare_control() {
    let html = render(json!({}), Toggle::make("alerts"));

    assert!(!html.contains("kxed-toggle-on"), "{html}");
    assert!(!html.contains("--kxed-toggle"), "{html}");
}

#[test]
fn choice_groups_link_to_their_field_labels_with_group_roles() {
    let radio = render(
        json!({}),
        Radio::make("plan")
            .label("Plan")
            .options([RadioOption::new("a", "A")]),
    );
    assert!(radio.contains("id=\"plan-label\""), "{radio}");
    assert!(radio.contains("aria-labelledby=\"plan-label\""), "{radio}");
    assert!(radio.contains("role=\"radiogroup\""), "{radio}");

    let flat_list = render(
        json!({}),
        CheckboxList::make("roles")
            .label("Roles")
            .options([CheckboxOption::new("dev", "Dev")]),
    );
    assert!(flat_list.contains("id=\"roles-label\""), "{flat_list}");
    assert!(
        flat_list.contains("aria-labelledby=\"roles-label\""),
        "{flat_list}"
    );
    assert!(flat_list.contains("role=\"group\""), "{flat_list}");

    let grouped_list = render(
        json!({}),
        CheckboxList::make("perms")
            .label("Permissions")
            .groups([CheckboxGroup::new(
                "Core",
                [CheckboxOption::new("read", "Read")],
            )]),
    );
    assert!(
        grouped_list.contains("id=\"perms-label\""),
        "{grouped_list}"
    );
    assert!(
        grouped_list.contains("aria-labelledby=\"perms-label\""),
        "{grouped_list}"
    );
    assert!(grouped_list.contains("role=\"group\""), "{grouped_list}");

    let toggle_buttons = render(
        json!({}),
        ToggleButtons::make("state")
            .label("State")
            .options([ToggleButtonOption::new("open", "Open")]),
    );
    assert!(
        toggle_buttons.contains("id=\"state-label\""),
        "{toggle_buttons}"
    );
    assert!(
        toggle_buttons.contains("aria-labelledby=\"state-label\""),
        "{toggle_buttons}"
    );
    assert!(
        toggle_buttons.contains("role=\"radiogroup\""),
        "{toggle_buttons}"
    );
}

/// 客户端规则的提示语里也有 required，只认原生布尔属性。
fn natively_required(html: &str) -> bool {
    html.contains(" required ") || html.contains(" required>")
}

#[test]
fn required_single_groups_put_aria_required_on_the_radiogroup() {
    for html in [
        render(
            json!({}),
            Radio::make("plan")
                .options([RadioOption::new("a", "A")])
                .required(),
        ),
        render(
            json!({}),
            ToggleButtons::make("plan")
                .options([ToggleButtonOption::new("a", "A")])
                .required(),
        ),
    ] {
        assert!(
            html.contains("role=\"radiogroup\" aria-required=\"true\""),
            "{html}"
        );
        assert_eq!(html.matches("aria-required").count(), 1, "{html}");
        assert!(natively_required(&html), "{html}");
    }
}

#[test]
fn required_multiple_groups_state_it_once_instead_of_on_every_option() {
    let option = || CheckboxOption::new("read", "Read");
    for html in [
        render(
            json!({}),
            CheckboxList::make("perms").options([option()]).required(),
        ),
        render(
            json!({}),
            CheckboxList::make("perms")
                .groups([CheckboxGroup::new("Posts", [option()])])
                .required(),
        ),
        render(
            json!({}),
            ToggleButtons::make("perms")
                .multiple()
                .options([ToggleButtonOption::new("read", "Read")])
                .required(),
        ),
    ] {
        assert!(!html.contains("aria-required"), "{html}");
        assert!(!natively_required(&html), "{html}");
        assert!(
            html.contains("aria-describedby=\"perms-required\""),
            "{html}"
        );
        assert!(html.contains("id=\"perms-required\""), "{html}");
    }
}
