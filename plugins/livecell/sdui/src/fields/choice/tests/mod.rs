//! 选项类字段的合同：分组、描述、服务端截断、转义出口、多列排布、布尔取值归一
//! 与开关两端装饰。断言全部基于渲染出的 HTML 与公开 API。

use super::GridDirection;
use crate::schema::ClosureCtx;
use crate::{
    Checkbox, CheckboxList, CheckboxOption, Color, Html, Radio, RadioOption, RenderOperation,
    SchemaComponent, Select, SelectOption, Toggle, ToggleButtonOption, ToggleButtons, Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod stored;

fn render(state: Value, component: impl SchemaComponent) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    component.render_schema(&ctx).into_string()
}

#[test]
fn native_select_folds_adjacent_groups_and_carries_descriptions_on_title() {
    let html = render(
        json!({}),
        Select::make("city").options([
            SelectOption::new("dxb", "Dubai")
                .group("UAE")
                .description("Emirate"),
            SelectOption::new("auh", "Abu Dhabi").group("UAE"),
            SelectOption::new("lon", "London").group("UK"),
            SelectOption::new("etc", "Elsewhere"),
        ]),
    );

    assert_eq!(html.matches("<optgroup").count(), 2, "{html}");
    assert!(html.contains("<optgroup label=\"UAE\">"), "{html}");
    assert!(html.contains("<optgroup label=\"UK\">"), "{html}");
    assert!(html.contains("title=\"Emirate\""), "{html}");
    assert!(
        html.find("Elsewhere") > html.find("</optgroup>"),
        "未分组的选项应该排在已关闭的分组之后\n{html}"
    );
}

#[test]
fn options_limit_truncates_before_the_markup_is_built() {
    let html = render(
        json!({}),
        Select::make("city")
            .options(
                (0..5).map(|index| SelectOption::new(format!("c{index}"), format!("City {index}"))),
            )
            .options_limit(2usize),
    );

    assert!(html.contains("City 0") && html.contains("City 1"), "{html}");
    assert!(!html.contains("City 2"), "{html}");
}

#[test]
fn searchable_select_renders_group_sections_that_hide_with_their_options() {
    let html = render(
        json!({}),
        Select::make("city")
            .options([
                SelectOption::new("dxb", "Dubai")
                    .group("UAE")
                    .description("Emirate"),
                SelectOption::new("lon", "London").group("UK"),
            ])
            .searchable(),
    );

    assert!(html.contains("class=\"kxed-select-group\""), "{html}");
    assert!(html.contains("kxed-select-group-label"), "{html}");
    assert!(html.contains("kxed-option-description"), "{html}");
    assert!(
        html.contains("&quot;Dubai&quot;.toLowerCase().includes(search.toLowerCase())"),
        "{html}"
    );
}

#[test]
fn searchable_select_names_its_listbox_after_the_field_label() {
    let options = || [SelectOption::new("open", "Open")];
    let labelled = render(
        json!({}),
        Select::make("status")
            .label("Status")
            .options(options())
            .searchable(),
    );
    let label = "<label id=\"status-label\" class=\"kxed-label\" for=\"status\">Status</label>";
    assert!(labelled.contains(label), "{labelled}");
    let list = "class=\"kxed-select-list\" role=\"listbox\" aria-labelledby=\"status-label\"";
    assert!(labelled.contains(list), "{labelled}");

    let derived = render(
        json!({}),
        Select::make("status").options(options()).searchable(),
    );
    let hidden = "<label id=\"status-label\" class=\"kxed-label kxed-sr-only\" for=\"status\">";
    assert!(derived.contains(hidden), "{derived}");
    assert!(derived.contains(list), "{derived}");
}

#[test]
fn option_labels_stay_escaped_until_option_html_is_asked_for_and_then_are_sanitized() {
    let label = "<strong>Dubai</strong><b onclick=\"alert(1)\">!</b><script>alert(2)</script>";
    let escaped = render(
        json!({}),
        Select::make("city")
            .options([SelectOption::new("dxb", label)])
            .searchable(),
    );
    assert!(
        escaped.contains("&lt;strong&gt;Dubai&lt;/strong&gt;"),
        "{escaped}"
    );

    let html = render(
        json!({}),
        Select::make("city")
            .options([SelectOption::new("dxb", label)])
            .searchable()
            .option_html(),
    );
    assert!(html.contains("<strong>Dubai</strong>!"), "{html}");
    // 搜索匹配用的转义纯文本副本仍带原文，这里只看真实标签。
    for removed in ["<b>", "<b ", "<script"] {
        assert!(!html.contains(removed), "{removed}: {html}");
    }

    // 原生 <option> 的内容模型不接受元素，因此 HTML 出口在这条路径上不成立。
    let native = render(
        json!({}),
        Select::make("city")
            .options([SelectOption::new("dxb", label)])
            .option_html(),
    );
    assert!(
        native.contains("&lt;strong&gt;Dubai&lt;/strong&gt;"),
        "{native}"
    );
}

#[test]
fn turning_off_label_wrapping_marks_the_option_text() {
    let html = render(
        json!({}),
        Select::make("city")
            .options([SelectOption::new("dxb", "Dubai")])
            .searchable()
            .wrap_option_labels_if(false),
    );

    assert!(html.contains("kxed-option-nowrap"), "{html}");
}

#[test]
fn radio_boolean_selects_the_value_a_toggle_wrote() {
    let html = render(
        json!({"agree": true}),
        Radio::make("agree").boolean_labels("Ja", "Nein"),
    );

    assert!(html.contains("Ja") && html.contains("Nein"), "{html}");
    assert!(
        html.contains(
            "checked data-livecell-bind=\"field:agree\" data-livecell-value=\"boolean\" name=\"agree\" type=\"radio\" value=\"1\""
        ),
        "{html}"
    );
    assert!(
        !html.contains(
            "checked data-livecell-bind=\"field:agree\" data-livecell-value=\"boolean\" name=\"agree\" type=\"radio\" value=\"0\""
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
        let expected = crate::is_truthy(Some(&stored));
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
        assert!(
            radio.contains(&format!(
                "checked data-livecell-bind=\"field:flag\" data-livecell-value=\"boolean\" name=\"flag\" type=\"radio\" value=\"{selected}\""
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
            .columns(2u16)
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
fn checkbox_list_reserves_a_grid_row_for_the_search_box() {
    let html = render(
        json!({}),
        CheckboxList::make("roles")
            .options([
                CheckboxOption::new("a", "Ops").description("On call"),
                CheckboxOption::new("b", "Dev"),
            ])
            .columns(2u16)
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
            .icons([("open", Html::dangerously_from_raw("<svg></svg>"))])
            .tooltips([("open", "Currently open")])
            .hidden_button_labels()
            .grouped()
            .columns(2u16),
    );

    assert!(html.contains("kxed-color-success"), "{html}");
    assert!(html.contains("kxed-toggle-button-icon"), "{html}");
    assert!(!html.contains(" title="), "{html}");
    assert!(html.contains(">Currently open</span>"), "{html}");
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
            "checked data-livecell-bind=\"field:agree\" data-livecell-value=\"boolean\" name=\"agree\" type=\"radio\" value=\"1\""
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
            .on_icon(Html::dangerously_from_raw("<svg></svg>"))
            .off_icon(Html::dangerously_from_raw("<svg></svg>"))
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
