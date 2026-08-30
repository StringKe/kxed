mod builder;
mod checkbox;
mod checkbox_list;
mod hidden;
mod key_value;
mod native;
mod number_input;
mod placeholder;
mod radio;
mod repeater;
mod select;
mod select_panel;
mod slider;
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
pub use hidden::Hidden;
pub use key_value::{KeyValue, KeyValueEntry};
pub use native::{ColorPicker, DatePicker, DateTimePicker, FileUpload, TimePicker};
pub use number_input::NumberInput;
pub use placeholder::Placeholder;
pub use radio::{Radio, RadioOption};
pub use repeater::{Repeater, RepeaterItem};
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
    ColorPicker,
    DatePicker,
    DateTimePicker,
    FileUpload,
    Hidden,
    KeyValue,
    NumberInput,
    Placeholder,
    Radio,
    Repeater,
    Select,
    Slider,
    TagsInput,
    TextInput,
    Textarea,
    TimePicker,
    Toggle,
    ToggleButtons
);
