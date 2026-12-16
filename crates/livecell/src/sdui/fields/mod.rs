mod autocomplete;
mod builder;
mod cascader;
mod checkbox;
mod checkbox_list;
mod chip;
mod choice;
mod code_editor;
mod file_upload;
mod form_effect;
mod hidden;
mod hint_action;
mod key_value;
mod markdown;
mod mask_input;
mod mentions;
mod money;
pub(crate) mod native;
mod number_input;
mod pin_input;
mod placeholder;
mod radio;
mod rating;
pub(crate) mod remote_options;
mod repeater;
mod rich_text;
pub(crate) mod secret;
mod segmented;
pub(crate) mod select;
pub(crate) mod select_panel;
mod slider;
mod tags_input;
#[cfg(test)]
mod tests;
mod text_input;
mod textarea;
mod toggle;
mod toggle_buttons;
mod transfer;
mod tree_select;

pub(crate) use autocomplete::listbox::render_combobox_chevron;
pub use autocomplete::{Autocomplete, AutocompleteOption};
pub use builder::{Builder, BuilderBlock, BuilderType};
pub use cascader::{Cascader, CascaderOption};
pub use checkbox::Checkbox;
pub use checkbox_list::{CheckboxGroup, CheckboxList, CheckboxOption};
pub use chip::{Chip, ChipGroup, ChipOption};
pub use choice::GridDirection;
pub use code_editor::{CodeEditor, CodeSyntax};
pub use file_upload::{
    FilePanelLayout, FileUpload, ImageUpload, IntoAccept, DEFAULT_IMAGE_MIME_TYPES,
};
pub use form_effect::FormEffect;
pub use hidden::Hidden;
pub use key_value::{KeyValue, KeyValueEntry};
pub use markdown::{MarkdownButton, MarkdownEditor};
pub use mask_input::MaskInput;
pub use mentions::{MentionOption, MentionQuery, Mentions};
pub use money::MoneyInput;
pub use native::{
    CalendarLevel, ColorPicker, DatePicker, DateRange, DateTimePicker, RangePicker, RangePreset,
    TimePicker,
};
pub use number_input::NumberInput;
pub use pin_input::{PinInput, PinInputType};
pub use placeholder::Placeholder;
pub use radio::{Radio, RadioOption};
pub use rating::Rating;
pub use repeater::{Repeater, RepeaterColumn, RepeaterItem};
pub use rich_text::{RichText, RichTextTool, RichTextToolGroup};
pub use secret::{SecretInput, SECRET_EXISTING_SENTINEL, SECRET_MASK_PLACEHOLDER};
pub use segmented::{SegmentedControl, SegmentedOption};
pub use select::{Select, SelectOption};
pub use slider::Slider;
pub use tags_input::TagsInput;
pub use text_input::TextInput;
pub use textarea::Textarea;
pub use toggle::Toggle;
pub use toggle_buttons::{ToggleButtonOption, ToggleButtons};
pub use transfer::{Transfer, TransferItem};
pub use tree_select::TreeSelect;

/// Repeater 与 KeyValue 的字段通用层：可编辑列表样式随字段 HTML 一起收集，页面不必手动引入。
fn collection_field(
    name: impl crate::sdui::schema::IntoClosure<String>,
    kind: crate::sdui::schema::ElementKind,
) -> crate::sdui::schema::field::Field {
    let mut field = crate::sdui::schema::field::Field::new(name, kind);
    field.assets = std::mem::take(&mut field.assets)
        .styles([crate::sdui::style!(file: "assets/collection.css")]);
    field
}

/// `[name, index, ...extra, identity?]`：Repeater / Builder 共享的 `$field.*` 定位参数。
fn collection_located_params(
    name: &str,
    index: usize,
    extra: Vec<serde_json::Value>,
    identity: Option<&serde_json::Value>,
) -> serde_json::Value {
    let mut params = vec![serde_json::json!(name), serde_json::json!(index)];
    params.extend(extra);
    if let Some(id) = identity {
        params.push(id.clone());
    }
    serde_json::Value::Array(params)
}

fn encode_action_params(params: &serde_json::Value) -> String {
    serde_json::to_string(params).expect("collection action params serialize")
}

fn render_collection_action_button(
    label: &str,
    action: &str,
    params: &serde_json::Value,
    extra_class: Option<&str>,
    sink: &mut crate::sdui::RenderSink<'_>,
) {
    use crate::sdui::{view, AttrBag, AttrBagExt};
    let mut attrs = AttrBag::new()
        .attr("type", "button")
        .aria("label", label)
        .data("livecell-click", action)
        .data("livecell-params", encode_action_params(params));
    if let Some(class) = extra_class {
        attrs = attrs.class(class);
    }
    sink.render(view! { <button ..attrs>{label}</button> });
}

/// 折叠开关只切 Alpine 局部状态，不发请求：Repeater 与 Builder 共用。
fn render_collection_toggle_button(
    class: &str,
    aria_label_key: &str,
    ctx: &crate::sdui::ClosureCtx<'_>,
    sink: &mut crate::sdui::RenderSink<'_>,
) {
    let aria_label = ctx.sdui(aria_label_key);
    let label = ctx.sdui("sdui-toggle");
    sink.render(crate::sdui::view! {
        <button
            type="button"
            class=class
            x-on:click="open=!open"
            :aria-expanded="open"
            aria-label=aria_label.as_str()
        >
            {label.as_str()}
        </button>
    });
}

/// 折叠体只在可折叠时外包容器，不可折叠时直接输出内容。
fn render_collapsible_collection_body(
    collapsible: bool,
    class: &str,
    sink: &mut crate::sdui::RenderSink<'_>,
    content: impl crate::sdui::RenderSsr,
) {
    use crate::sdui::{view, AttrBag, AttrBagExt};
    if !collapsible {
        content.render_to(sink);
        return;
    }
    let attrs = repeater::ITEM_BODY_TRANSITION.into_iter().fold(
        AttrBag::new().class(class).attr("x-show", "open"),
        |body, (name, value)| body.attr(name, value),
    );
    sink.render(view! { <div ..attrs>{content}</div> });
}

crate::sdui::schema::impl_schema_render!(
    Autocomplete,
    Builder,
    Cascader,
    Checkbox,
    CheckboxList,
    Chip,
    ChipGroup,
    CodeEditor,
    ColorPicker,
    DatePicker,
    DateTimePicker,
    FileUpload,
    Hidden,
    ImageUpload,
    KeyValue,
    MarkdownEditor,
    MaskInput,
    Mentions,
    MoneyInput,
    NumberInput,
    PinInput,
    Placeholder,
    Radio,
    RangePicker,
    Rating,
    Repeater,
    RichText,
    SecretInput,
    SegmentedControl,
    Select,
    Slider,
    TagsInput,
    TextInput,
    Textarea,
    TimePicker,
    Toggle,
    ToggleButtons,
    Transfer,
    TreeSelect
);

hint_action::field_hint_action_builders!(
    Autocomplete,
    Cascader,
    CodeEditor,
    ColorPicker,
    DatePicker,
    DateTimePicker,
    MarkdownEditor,
    MaskInput,
    Mentions,
    MoneyInput,
    NumberInput,
    PinInput,
    RangePicker,
    RichText,
    SecretInput,
    Select,
    Slider,
    TagsInput,
    TextInput,
    Textarea,
    TimePicker,
    TreeSelect
);
