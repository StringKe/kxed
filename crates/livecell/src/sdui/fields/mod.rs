mod autocomplete;
mod builder;
mod cascader;
mod checkbox;
mod checkbox_list;
mod chip;
mod choice;
mod code_editor;
mod file_upload;
mod hidden;
mod hint_action;
mod key_value;
mod markdown;
mod mask_input;
mod mentions;
mod money;
mod native;
mod number_input;
mod pin_input;
mod placeholder;
mod radio;
mod rating;
pub(crate) mod remote_options;
mod repeater;
mod rich_text;
mod segmented;
mod select;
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

pub use autocomplete::{Autocomplete, AutocompleteOption};
pub use builder::{Builder, BuilderBlock, BuilderType};
pub use cascader::{Cascader, CascaderOption};
pub use checkbox::Checkbox;
pub use checkbox_list::{CheckboxList, CheckboxOption};
pub use chip::{Chip, ChipGroup, ChipOption};
pub use choice::GridDirection;
pub use code_editor::{CodeEditor, CodeSyntax};
pub use file_upload::{FilePanelLayout, FileUpload};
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

macro_rules! schema_field {
    ($($field:ty),+ $(,)?) => {$(
        impl crate::sdui::schema::SchemaComponent for $field {
            fn render_schema(&self, ctx: &crate::sdui::ClosureCtx<'_>) -> crate::sdui::Html {
                self.render_with_context(ctx)
            }
        }
    )+};
}

schema_field!(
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
    Select,
    Slider,
    TagsInput,
    TextInput,
    Textarea,
    TimePicker,
    TreeSelect
);
