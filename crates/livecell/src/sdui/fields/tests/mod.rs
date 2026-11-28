use super::{
    Builder, BuilderBlock, BuilderType, CheckboxList, CheckboxOption, FileUpload, KeyValue,
    KeyValueEntry, NumberInput, Repeater, RepeaterItem, Select, SelectOption, Slider, TagsInput,
    ToggleButtonOption, ToggleButtons,
};
use crate::sdui::{LiveBinding, Rule, Schema, TextInput};

mod live;
mod locked;
mod motion;
mod readonly;
mod size;
mod stored;

#[test]
fn file_upload_uses_upload_directive_without_model_dispatch() {
    let html = FileUpload::make("avatar")
        .multiple()
        .live()
        .render()
        .into_string();
    assert!(html.contains("data-livecell-upload=\"field:avatar\""));
    assert!(html.contains(" multiple"));
    assert!(!html.contains("data-livecell-model"));
    assert!(html.contains("x-on:kxed:upload-progress.dot.window"));
    assert!(!html.contains("x-on:kxed:upload.progress.window"));
}

#[test]
fn file_upload_failed_state_stays_visible() {
    let html = FileUpload::make("avatar").render().into_string();
    assert!(
        html.contains("x-data=\"kxedUploadStatus({&quot;field&quot;:&quot;field:avatar&quot;})\"")
    );
    assert!(html.contains("uploading || failed"));
    assert!(html.contains("x-bind:data-failed=\"failed\""));
    assert!(html.contains("x-on:kxed:upload-failed.dot.window=\"receive($event)\""));
    assert!(html.contains("class=\"kxed-upload-error\""));
    assert!(html.contains("role=\"alert\""));
    assert!(html.contains("Upload failed"));
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn slider_renders_range_contract_and_live_binding() {
    let html = Slider::make("volume")
        .value("25")
        .min("10")
        .max("90")
        .step("5")
        .live_with(LiveBinding::new().on_change())
        .render()
        .into_string();
    assert!(html.contains("type=\"range\""));
    assert!(html.contains("min=\"10\""));
    assert!(html.contains("max=\"90\""));
    assert!(html.contains("step=\"5\""));
    assert!(html.contains("data-livecell-model=\"field:volume\""));
}

#[test]
fn tags_input_keeps_structured_value_metadata_and_semantic_tags() {
    let html = TagsInput::make("tags")
        .tags(["rust", "alpine"])
        .separator("|")
        .live()
        .render()
        .into_string();
    assert!(html.contains("class=\"kxed-tags-input\""));
    assert!(html.contains("class=\"kxed-tag\""));
    assert!(html.contains("value=\"rust|alpine\""));
    assert!(html.contains("data-livecell-value=\"tags\""));
    assert!(html.contains("data-livecell-separator=\"|\""));
}

#[test]
fn toggle_buttons_support_single_and_array_state_without_custom_javascript() {
    let html = ToggleButtons::make("roles")
        .options([
            ToggleButtonOption::new("admin", "Admin"),
            ToggleButtonOption::new("editor", "Editor"),
        ])
        .values(vec!["admin".to_string()])
        .multiple()
        .live()
        .render()
        .into_string();
    assert!(html.contains("class=\"kxed-toggle-buttons\""));
    assert!(html.contains("type=\"checkbox\""));
    assert!(html.contains("value=\"admin\""));
    assert!(html.contains(" checked"));
    assert!(html.contains("data-livecell-value=\"array\""));
    assert!(html.contains("data-livecell-model=\"field:roles\""));
}

#[test]
fn checkbox_list_search_is_alpine_local_ui_state() {
    let html = CheckboxList::make("countries")
        .options([
            CheckboxOption::new("ae", "United Arab Emirates"),
            CheckboxOption::new("gb", "United Kingdom"),
        ])
        .searchable()
        .search_placeholder("Find country")
        .render()
        .into_string();
    assert!(html.contains("x-data=\"{search:&#39;&#39;}\""));
    assert!(html.contains("x-model=\"search\""));
    assert!(html.contains("placeholder=\"Find country\""));
    assert!(html.contains("United Arab Emirates"));
    assert!(!html.contains("data-livecell-model=\"field:countries:search\""));
}

#[test]
fn select_supports_local_and_remote_search_dynamic_options_and_pagination() {
    let local = Select::make("country")
        .options([SelectOption::new("ae", "United Arab Emirates")])
        .searchable()
        .render()
        .into_string();
    assert!(local.contains("x-model=\"search\""));
    assert!(local.contains("x-show="));

    let remote = Select::make("country")
        .options_with(|_| vec![SelectOption::new("gb", "United Kingdom")])
        .remote("countries.options")
        .search_value("uni")
        .loading(true)
        .has_more(true)
        .load_more_action("loadCountries")
        .live()
        .render()
        .into_string();
    assert!(remote.contains("data-livecell-model=\"field:country:search\""));
    assert!(remote.contains("data-livecell-click=\"loadCountries\""));
    assert!(remote.contains("role=\"status\""));
    assert!(remote.contains("United Kingdom"));
    assert!(!remote.contains("includes(search"));
}

#[test]
fn single_searchable_select_collapses_into_a_trigger_with_a_dropdown() {
    let options = || {
        [
            SelectOption::new("ae", "United Arab Emirates"),
            SelectOption::new("gb", "United Kingdom"),
        ]
    };
    let html = Select::make("country")
        .label("Country")
        .options(options())
        .value("gb")
        .searchable()
        .render()
        .into_string();
    assert!(html.contains("role=\"combobox\""));
    assert!(html.contains("aria-controls=\"country-listbox\""));
    assert!(html.contains("x-show=\"open\""));
    let trigger = &html[html.find("role=\"combobox\"").unwrap()..];
    assert!(trigger[..trigger.find("</div>").unwrap()].contains("United Kingdom"));

    let multiple = Select::make("countries")
        .options(options())
        .multiple()
        .searchable()
        .render()
        .into_string();
    assert!(!multiple.contains("role=\"combobox\""));
}

#[test]
fn single_select_shows_the_same_empty_placeholder_as_tree_select_unless_overridden() {
    let options = || [SelectOption::new("team", "Team")];
    let plain = Select::make("plan")
        .options(options())
        .render()
        .into_string();
    assert!(
        plain.contains("<option value=\"\">Not selected</option>"),
        "{plain}"
    );
    let custom = Select::make("plan")
        .options(options())
        .placeholder("Pick a plan")
        .render()
        .into_string();
    assert!(
        custom.contains("<option value=\"\">Pick a plan</option>"),
        "{custom}"
    );
    assert!(!custom.contains("Not selected"), "{custom}");
    let multiple = Select::make("plan")
        .options(options())
        .multiple()
        .render()
        .into_string();
    assert!(!multiple.contains("<option value=\"\">"), "{multiple}");
}

#[test]
fn required_single_select_placeholder_cannot_be_chosen_again() {
    let select = || {
        Select::make("role")
            .options([SelectOption::new("admin", "Admin")])
            .placeholder("Pick a role")
    };
    let empty = select().rules([Rule::required()]).render().into_string();
    assert!(
        empty.contains("<option disabled selected value=\"\">Pick a role</option>"),
        "{empty}"
    );
    let chosen = select().required().value("admin").render().into_string();
    assert!(
        chosen.contains("<option disabled value=\"\">Pick a role</option>"),
        "{chosen}"
    );
    let stale = select().required().value("gone").render().into_string();
    assert!(
        stale.contains("<option disabled selected value=\"\">Pick a role</option>"),
        "{stale}"
    );
    let optional = select().value("admin").render().into_string();
    assert!(
        optional.contains("<option value=\"\">Pick a role</option>"),
        "{optional}"
    );
}

#[test]
fn key_value_uses_nested_structured_update_targets_and_action_calls() {
    let html = KeyValue::make("headers")
        .entries([KeyValueEntry::new("accept", "application/json")])
        .add_action("addHeader")
        .delete_action("deleteHeader")
        .live()
        .render()
        .into_string();
    assert!(html.contains("class=\"kxed-key-value\""));
    assert!(html.contains("data-livecell-model=\"field:headers.0.key\""));
    assert!(html.contains("data-livecell-model=\"field:headers.0.value\""));
    assert!(html.contains("data-livecell-click=\"addHeader\""));
    assert!(html.contains("data-livecell-click=\"deleteHeader\""));
}

#[test]
fn repeater_scopes_static_child_field_names_and_emits_stable_item_actions() {
    let html = Repeater::make("members")
        .items([
            RepeaterItem::make("alice")
                .label("Alice")
                .schema(Schema::new().component(TextInput::make("email").live())),
            RepeaterItem::make("bob")
                .label("Bob")
                .schema(Schema::new().component(TextInput::make("email").live())),
        ])
        .add_action("addMember")
        .delete_action("deleteMember")
        .reorder_action("reorderMember")
        .render()
        .into_string();
    assert!(html.contains("name=\"members.0.email\""));
    assert!(html.contains("data-livecell-model=\"field:members.1.email\""));
    assert!(html.contains("data-livecell-key=\"repeater:members:alice\""));
    assert!(html.contains("data-livecell-click=\"addMember\""));
    assert!(html.contains("data-livecell-click=\"deleteMember\""));
    assert!(html.contains("data-livecell-click=\"reorderMember\""));
}

#[test]
fn repeater_defaults_to_owned_field_calls() {
    let html = Repeater::make("members")
        .schema(Schema::new().component(TextInput::make("email").live()))
        .render()
        .into_string();
    assert!(html.contains("data-livecell-click=\"$field.add\""));
    assert!(html.contains("data-livecell-params=\"[&quot;members&quot;]\""));
}

#[test]
fn builder_scopes_typed_blocks_and_exposes_server_owned_block_actions() {
    let html = Builder::make("content")
        .blocks([BuilderBlock::make("hero-1", "hero")
            .label("Hero")
            .schema(Schema::new().component(TextInput::make("headline").live()))])
        .types([
            BuilderType::new("hero", "Hero"),
            BuilderType::new("quote", "Quote"),
        ])
        .add_action("addBlock")
        .delete_action("deleteBlock")
        .reorder_action("reorderBlock")
        .render()
        .into_string();
    assert!(html.contains("data-builder-type=\"hero\""));
    assert!(html.contains("name=\"content.0.headline\""));
    assert!(html.contains("data-livecell-model=\"field:content.0.headline\""));
    assert!(html.contains("data-livecell-click=\"addBlock\""));
}

#[test]
fn number_input_keeps_the_constraints_its_rules_declared() {
    let ruled = NumberInput::make("seats")
        .rule(Rule::between(1.0, 50.0))
        .rule(Rule::integer())
        .render()
        .into_string();
    assert!(ruled.contains("step=\"1\""), "{ruled}");
    assert!(ruled.contains("inputmode=\"numeric\""), "{ruled}");
    assert!(
        ruled.contains("min=\"1\"") && ruled.contains("max=\"50\""),
        "{ruled}"
    );
    assert!(!ruled.contains("step=\"any\""), "{ruled}");

    // 作者显式写的 step 仍然最优先，规则只在没人声明时兜底。
    let authored = NumberInput::make("seats")
        .rule(Rule::integer())
        .step("5")
        .render()
        .into_string();
    assert!(authored.contains("step=\"5\""), "{authored}");

    let plain = NumberInput::make("seats").render().into_string();
    assert!(plain.contains("step=\"any\""), "{plain}");
    assert!(plain.contains("inputmode=\"decimal\""), "{plain}");
}

#[test]
fn number_input_shows_the_decimals_its_step_declares() {
    let render = |value: &str, step: &str| {
        NumberInput::make("fee")
            .step(step.to_owned())
            .value(value.to_owned())
            .render()
            .into_string()
    };
    assert!(render("8.0", "0.01").contains("value=\"8.00\""));
    assert!(render("99", "0.01").contains("value=\"99.00\""));
    assert!(render("-1.5", "0.01").contains("value=\"-1.50\""));
    assert!(render("12.345", "0.01").contains("value=\"12.345\""));
    assert!(render("5", "1").contains("value=\"5\""));
    assert!(render("", "0.01").contains("value=\"\""));
}
