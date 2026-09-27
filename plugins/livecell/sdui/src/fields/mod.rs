mod builder;
mod checkbox;
mod checkbox_list;
mod choice;
mod codeeditor;
mod fileupload;
mod hidden;
mod key_value;
#[cfg(test)]
mod live_tests;
mod markdown;
mod native;
mod number_input;
mod placeholder;
mod radio;
mod repeater;
mod richtext;
mod select;
mod select_panel;
mod slider;
#[cfg(test)]
mod stored_tests;
mod tags_input;
#[cfg(test)]
mod tests;
mod text_input;
mod textarea;
mod toggle;
mod toggle_buttons;

pub use builder::{Builder, BuilderBlock, BuilderType};
pub use checkbox::Checkbox;
pub use checkbox_list::{CheckboxList, CheckboxOption};
pub use choice::GridDirection;
pub use codeeditor::{CodeEditor, CodeLanguage};
pub use fileupload::{FilePanelLayout, FileUpload};
pub use hidden::Hidden;
pub use key_value::{KeyValue, KeyValueEntry};
pub use markdown::{MarkdownButton, MarkdownEditor};
pub use native::{ColorPicker, DatePicker, DateTimePicker, TimePicker};
pub use number_input::NumberInput;
pub use placeholder::Placeholder;
pub use radio::{Radio, RadioOption};
pub use repeater::{Repeater, RepeaterColumn, RepeaterItem};
pub use richtext::{RichText, RichTextTool, RichTextToolGroup};
pub use select::{Select, SelectOption};
pub use slider::Slider;
pub use tags_input::TagsInput;
pub use text_input::TextInput;
pub use textarea::Textarea;
pub use toggle::Toggle;
pub use toggle_buttons::{ToggleButtonOption, ToggleButtons};

macro_rules! schema_field {
    ($($field:ty),+ $(,)?) => {$(
        impl crate::schema::SchemaComponent for $field {
            fn render_schema(&self, context: &crate::ClosureCtx<'_>) -> crate::Html {
                self.render_with_context(context)
            }
        }
    )+};
}

schema_field!(
    Builder,
    Checkbox,
    CheckboxList,
    CodeEditor,
    ColorPicker,
    DatePicker,
    DateTimePicker,
    FileUpload,
    Hidden,
    KeyValue,
    MarkdownEditor,
    NumberInput,
    Placeholder,
    Radio,
    Repeater,
    RichText,
    Select,
    Slider,
    TagsInput,
    TextInput,
    Textarea,
    TimePicker,
    Toggle,
    ToggleButtons
);
