use super::super::attributes::HtmlAttributes;
use super::super::element::{
    boolean_attribute, global_attribute_methods, number_attribute, render_void, text_attribute,
    ToHtml,
};
use crate::Html;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HtmlInput {
    attributes: HtmlAttributes,
}

impl HtmlInput {
    pub fn new() -> Self {
        Self::default()
    }

    global_attribute_methods!();

    text_attribute!(r#type, "type");
    text_attribute!(name, "name");
    text_attribute!(value, "value");
    text_attribute!(placeholder, "placeholder");
    text_attribute!(autocomplete, "autocomplete");
    text_attribute!(min, "min");
    text_attribute!(max, "max");
    text_attribute!(step, "step");
    text_attribute!(pattern, "pattern");
    text_attribute!(list, "list");
    number_attribute!(minlength, "minlength", usize);
    number_attribute!(maxlength, "maxlength", usize);
    number_attribute!(size, "size", usize);
    boolean_attribute!(disabled, "disabled");
    boolean_attribute!(readonly, "readonly");
    boolean_attribute!(required, "required");
    boolean_attribute!(checked, "checked");
    boolean_attribute!(multiple, "multiple");
}

impl ToHtml for HtmlInput {
    fn to_html(self) -> Html {
        render_void("input", &self.attributes)
    }
}

impl From<HtmlInput> for Html {
    fn from(element: HtmlInput) -> Self {
        element.to_html()
    }
}
