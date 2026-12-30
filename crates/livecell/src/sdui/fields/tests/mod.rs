use super::{
    Builder, BuilderBlock, BuilderType, CheckboxList, CheckboxOption, FileUpload, KeyValue,
    KeyValueEntry, Repeater, RepeaterItem, Slider, TagsInput, ToggleButtonOption, ToggleButtons,
};
use crate::sdui::{LiveBinding, Schema, TextInput};

mod live;
mod locked;
mod money;
mod motion;
mod number_input;
mod readonly;
mod secret;
mod select;
mod select_stale;
mod size;
mod stored;

/// 字段错误行的开始标签：没有 `hidden` 就是出错，外观由样式按它判断。
pub(super) fn error_row<'a>(html: &'a str, name: &str) -> &'a str {
    let id = format!("id=\"{name}-error\"");
    html.split("<p ")
        .filter_map(|rest| rest.split('>').next())
        .find(|tag| tag.contains(&id))
        .expect("error row")
}

#[test]
fn file_upload_uses_upload_directive_without_model_dispatch() {
    let html = FileUpload::make("avatar")
        .multiple()
        .live()
        .render_to_string();
    assert!(html.contains("data-livecell-upload=\"field:avatar\""));
    assert!(html.contains(" multiple"));
    assert!(!html.contains("data-livecell-model"));
    assert!(html.contains("x-on:kxed:upload-progress.dot.window"));
    assert!(!html.contains("x-on:kxed:upload.progress.window"));
}

#[test]
fn monospace_text_input_marks_only_the_input() {
    let html = TextInput::make("slug").monospace().render_to_string();
    assert_eq!(html.matches("data-kxed-monospace").count(), 1, "{html}");
    let input = &html[html.find("<input").expect("input")..];
    assert!(
        input[..input.find('>').unwrap()].contains("data-kxed-monospace"),
        "{html}"
    );
    assert!(
        !TextInput::make("slug")
            .render_to_string()
            .contains("data-kxed-monospace")
    );
}

#[test]
fn file_upload_failed_state_stays_visible() {
    let html = FileUpload::make("avatar").render_to_string();
    assert!(
        html.contains("x-data=\"kxedUploadStatus({&quot;field&quot;:&quot;field:avatar&quot;})\"")
    );
    assert!(html.contains("x-show=\"failed\""));
    assert!(html.contains("x-bind:data-failed=\"failed\""));
    assert!(html.contains("x-on:kxed:upload-failed.dot.window=\"receive($event)\""));
    assert!(html.contains("class=\"kxed-upload-error\""));
    assert!(html.contains("class=\"kxed-upload-busy\""));
    assert!(html.contains("x-bind:data-kxed-pending=\"uploading\""));
    assert!(html.contains("role=\"alert\""));
    assert!(html.contains("Upload failed"));
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn slider_renders_custom_contract_and_live_binding() {
    let html = Slider::make("volume")
        .value("25")
        .min("10")
        .max("90")
        .step("5")
        .live_with(LiveBinding::new().on_change())
        .render_to_string();
    assert!(!html.contains("type=\"range\""), "{html}");
    assert!(html.contains("data-livecell-slider"), "{html}");
    assert!(html.contains("role=\"slider\""), "{html}");
    assert!(html.contains("data-min=\"10\""), "{html}");
    assert!(html.contains("data-max=\"90\""), "{html}");
    assert!(html.contains("data-step=\"5\""), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:volume\""),
        "{html}"
    );
}

#[test]
fn tags_input_keeps_structured_value_metadata_and_semantic_tags() {
    let html = TagsInput::make("tags")
        .tags(["rust", "alpine"])
        .separator("|")
        .live()
        .render_to_string();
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
        .render_to_string();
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
        .render_to_string();
    assert!(html.contains("x-data=\"kxedOptionFilter()\""));
    assert!(html.contains("x-model=\"search\""));
    assert!(
        html.contains("data-kxed-search-text=\"United Arab Emirates\" x-show=\"matches($el)\"")
    );
    assert!(html.contains("placeholder=\"Find country\""));
    assert!(html.contains("United Arab Emirates"));
    assert!(!html.contains("data-livecell-model=\"field:countries:search\""));
}

#[test]
fn key_value_uses_nested_structured_update_targets_and_action_calls() {
    let html = KeyValue::make("headers")
        .entries([KeyValueEntry::new("accept", "application/json")])
        .add_action("addHeader")
        .delete_action("deleteHeader")
        .live()
        .render_to_string();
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
        .render_to_string();
    assert!(html.contains("name=\"members.0.email\""));
    assert!(html.contains("data-livecell-model=\"field:members.1.email\""));
    assert!(html.contains("data-livecell-key=\"repeater:members:alice\""));
    assert!(html.contains("data-livecell-click=\"addMember\""));
    assert!(html.contains("data-livecell-click=\"deleteMember\""));
    assert!(html.contains("data-livecell-click=\"reorderMember\""));
    assert!(html.contains("data-livecell-reorder=\"reorderMember\""));
    assert!(html.contains("data-livecell-reorder-params=\"[1,&quot;bob&quot;,0]\""));
}

#[test]
fn repeater_defaults_to_owned_field_calls() {
    let html = Repeater::make("members")
        .schema(Schema::new().component(TextInput::make("email").live()))
        .render_to_string();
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
        .render_to_string();
    assert!(html.contains("data-builder-type=\"hero\""));
    assert!(html.contains("name=\"content.0.headline\""));
    assert!(html.contains("data-livecell-model=\"field:content.0.headline\""));
    assert!(html.contains("data-livecell-click=\"addBlock\""));
}
