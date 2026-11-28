use super::super::attributes::HtmlAttributes;
use super::super::element::{
    boolean_attribute, global_attribute_methods, number_attribute, render_container,
    text_attribute, ToHtml,
};
use crate::Html;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HtmlTextarea {
    attributes: HtmlAttributes,
    children: Vec<Html>,
}

impl HtmlTextarea {
    pub fn new() -> Self {
        Self::default()
    }

    global_attribute_methods!();

    text_attribute!(name, "name");
    text_attribute!(placeholder, "placeholder");
    text_attribute!(wrap, "wrap");
    text_attribute!(autocomplete, "autocomplete");
    number_attribute!(rows, "rows", u16);
    number_attribute!(cols, "cols", u16);
    number_attribute!(maxlength, "maxlength", usize);
    number_attribute!(minlength, "minlength", usize);
    boolean_attribute!(disabled, "disabled");
    boolean_attribute!(readonly, "readonly");
    boolean_attribute!(required, "required");

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
        self
    }
}

impl ToHtml for HtmlTextarea {
    fn to_html(self) -> Html {
        render_container("textarea", &self.attributes, &self.children)
    }
}

impl From<HtmlTextarea> for Html {
    fn from(element: HtmlTextarea) -> Self {
        element.to_html()
    }
}
