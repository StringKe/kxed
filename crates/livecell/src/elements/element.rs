use super::attributes::HtmlAttributes;
use super::names::validate_name;
use crate::Html;

macro_rules! text_attribute {
    ($method:ident, $name:literal) => {
        pub fn $method(mut self, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.attr($name, value);
            self
        }
    };
}

macro_rules! number_attribute {
    ($method:ident, $name:literal, $type:ty) => {
        pub fn $method(mut self, value: $type) -> Self {
            self.attributes = self.attributes.attr($name, value.to_string());
            self
        }
    };
}

macro_rules! boolean_attribute {
    ($method:ident, $name:literal) => {
        pub fn $method(mut self) -> Self {
            self.attributes = self.attributes.boolean($name, true);
            self
        }
    };
}

macro_rules! global_attribute_methods {
    () => {
        pub fn id(mut self, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.id(value);
            self
        }
        pub fn class(mut self, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.class(value);
            self
        }
        pub fn title(mut self, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.title(value);
            self
        }
        pub fn lang(mut self, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.lang(value);
            self
        }
        pub fn dir(mut self, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.dir(value);
            self
        }
        pub fn hidden(mut self, value: bool) -> Self {
            self.attributes = self.attributes.hidden(value);
            self
        }
        pub fn autofocus(mut self, value: bool) -> Self {
            self.attributes = self.attributes.autofocus(value);
            self
        }
        pub fn inert(mut self, value: bool) -> Self {
            self.attributes = self.attributes.inert(value);
            self
        }
        pub fn tabindex(mut self, value: i32) -> Self {
            self.attributes = self.attributes.tabindex(value);
            self
        }
        pub fn spellcheck(mut self, value: bool) -> Self {
            self.attributes = self.attributes.spellcheck(value);
            self
        }
        pub fn inputmode(mut self, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.inputmode(value);
            self
        }
        pub fn role(mut self, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.role(value);
            self
        }
        pub fn data(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.data(name, value);
            self
        }
        pub fn aria(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.aria(name, value);
            self
        }
        pub fn attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
            self.attributes = self.attributes.attr(name, value);
            self
        }
        pub fn on(
            mut self,
            event: $crate::elements::DomEvent,
            action: $crate::elements::EventAction,
        ) -> Self {
            self.attributes = self.attributes.on(event, action);
            self
        }
        pub fn with_attributes(mut self, attributes: $crate::HtmlAttributes) -> Self {
            self.attributes = attributes;
            self
        }
    };
}

macro_rules! container_element {
    ($name:ident, $tag:literal) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct $name {
            attributes: $crate::HtmlAttributes,
            children: Vec<$crate::Html>,
        }
        impl $name {
            pub fn new() -> Self {
                <Self as Default>::default()
            }
            $crate::elements::element::global_attribute_methods!();
            pub fn child(mut self, child: impl Into<$crate::Html>) -> Self {
                self.children.push(child.into());
                self
            }
            pub fn children(mut self, children: impl IntoIterator<Item = $crate::Html>) -> Self {
                self.children.extend(children);
                self
            }
        }
        impl $crate::ToHtml for $name {
            fn to_html(self) -> $crate::Html {
                $crate::elements::element::render_container($tag, &self.attributes, &self.children)
            }
        }
        impl From<$name> for $crate::Html {
            fn from(element: $name) -> Self {
                <$name as $crate::ToHtml>::to_html(element)
            }
        }
    };
}

macro_rules! void_element {
    ($name:ident, $tag:literal) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct $name {
            attributes: $crate::HtmlAttributes,
        }
        impl $name {
            pub fn new() -> Self {
                <Self as Default>::default()
            }
            $crate::elements::element::global_attribute_methods!();
        }
        impl $crate::ToHtml for $name {
            fn to_html(self) -> $crate::Html {
                $crate::elements::element::render_void($tag, &self.attributes)
            }
        }
        impl From<$name> for $crate::Html {
            fn from(element: $name) -> Self {
                <$name as $crate::ToHtml>::to_html(element)
            }
        }
    };
}

pub trait ToHtml {
    fn to_html(self) -> Html;
}

impl ToHtml for Html {
    fn to_html(self) -> Html {
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlElement {
    tag: String,
    attributes: HtmlAttributes,
    children: Vec<Html>,
}

impl HtmlElement {
    pub fn new(tag: impl Into<String>) -> Self {
        let tag = tag.into();
        validate_name(&tag).unwrap_or_else(|error| panic!("invalid HTML tag name: {error}"));
        Self {
            tag,
            attributes: HtmlAttributes::new(),
            children: Vec::new(),
        }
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

impl ToHtml for HtmlElement {
    fn to_html(self) -> Html {
        render_container(&self.tag, &self.attributes, &self.children)
    }
}

impl From<HtmlElement> for Html {
    fn from(element: HtmlElement) -> Self {
        element.to_html()
    }
}

pub(crate) fn render_container(tag: &str, attributes: &HtmlAttributes, children: &[Html]) -> Html {
    let children_len: usize = children.iter().map(|child| child.rendered().len()).sum();
    let mut output = String::with_capacity(children_len + tag.len() * 2 + 5);
    let mut assets = crate::Assets::default();
    output.push('<');
    output.push_str(tag);
    attributes.write(&mut output);
    output.push('>');
    for child in children {
        output.push_str(child.rendered());
        assets.extend(child.assets());
    }
    output.push_str("</");
    output.push_str(tag);
    output.push('>');
    Html::dangerously_from_raw(output).with_assets(&assets)
}

pub(crate) fn render_void(tag: &str, attributes: &HtmlAttributes) -> Html {
    let mut output = String::new();
    output.push('<');
    output.push_str(tag);
    attributes.write(&mut output);
    output.push('>');
    Html::dangerously_from_raw(output)
}

pub(crate) use boolean_attribute;
pub(crate) use container_element;
pub(crate) use global_attribute_methods;
pub(crate) use number_attribute;
pub(crate) use text_attribute;
pub(crate) use void_element;
