use super::super::attributes::HtmlAttributes;
use super::super::element::{
    boolean_attribute, global_attribute_methods, number_attribute, render_container,
    text_attribute, ToHtml,
};
use crate::Html;

macro_rules! select_container {
    ($name:ident, $tag:literal) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct $name {
            attributes: HtmlAttributes,
            children: Vec<Html>,
        }

        impl $name {
            pub fn new() -> Self {
                Self::default()
            }
            global_attribute_methods!();
            pub fn child(mut self, child: impl Into<Html>) -> Self {
                self.children.push(child.into());
                self
            }
            pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
                self.children.extend(children);
                self
            }
        }

        impl ToHtml for $name {
            fn to_html(self) -> Html {
                render_container($tag, &self.attributes, &self.children)
            }
        }
        impl From<$name> for Html {
            fn from(element: $name) -> Self {
                element.to_html()
            }
        }
    };
}

select_container!(HtmlSelect, "select");
select_container!(HtmlOption, "option");
select_container!(HtmlOptgroup, "optgroup");

impl HtmlSelect {
    text_attribute!(name, "name");
    text_attribute!(autocomplete, "autocomplete");
    number_attribute!(size, "size", usize);
    boolean_attribute!(disabled, "disabled");
    boolean_attribute!(required, "required");
    boolean_attribute!(multiple, "multiple");
}

impl HtmlOption {
    text_attribute!(value, "value");
    text_attribute!(label, "label");
    boolean_attribute!(selected, "selected");
    boolean_attribute!(disabled, "disabled");
}

impl HtmlOptgroup {
    text_attribute!(label, "label");
    boolean_attribute!(disabled, "disabled");
}
