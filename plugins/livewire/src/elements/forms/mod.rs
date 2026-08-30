use super::element::{boolean_attribute, container_element, text_attribute};

mod input;
mod select;
mod textarea;

pub use input::HtmlInput;
pub use select::{HtmlOptgroup, HtmlOption, HtmlSelect};
pub use textarea::HtmlTextarea;

container_element!(HtmlForm, "form");
container_element!(HtmlLabel, "label");
container_element!(HtmlButton, "button");
container_element!(HtmlFieldset, "fieldset");
container_element!(HtmlLegend, "legend");
container_element!(HtmlDatalist, "datalist");
container_element!(HtmlOutput, "output");
container_element!(HtmlProgress, "progress");
container_element!(HtmlMeter, "meter");

impl HtmlForm {
    text_attribute!(action, "action");
    text_attribute!(method, "method");
    text_attribute!(autocomplete, "autocomplete");
    boolean_attribute!(novalidate, "novalidate");
}

impl HtmlLabel {
    text_attribute!(r#for, "for");
}

impl HtmlButton {
    text_attribute!(r#type, "type");
    text_attribute!(name, "name");
    text_attribute!(value, "value");
    boolean_attribute!(disabled, "disabled");
}

impl HtmlFieldset {
    text_attribute!(name, "name");
    boolean_attribute!(disabled, "disabled");
}

impl HtmlOutput {
    text_attribute!(r#for, "for");
    text_attribute!(name, "name");
}

impl HtmlProgress {
    text_attribute!(value, "value");
    text_attribute!(max, "max");
}

impl HtmlMeter {
    text_attribute!(value, "value");
    text_attribute!(min, "min");
    text_attribute!(max, "max");
    text_attribute!(low, "low");
    text_attribute!(high, "high");
    text_attribute!(optimum, "optimum");
}
