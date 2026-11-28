use super::attributes::HtmlAttributes;
use super::element::{
    container_element, global_attribute_methods, render_container, text_attribute, void_element,
    ToHtml,
};
use crate::Html;

container_element!(HtmlBody, "body");
container_element!(HtmlHead, "head");
container_element!(HtmlTitle, "title");
container_element!(HtmlStyle, "style");
container_element!(HtmlScript, "script");
container_element!(HtmlNoscript, "noscript");
container_element!(HtmlTemplate, "template");
container_element!(HtmlSlot, "slot");
void_element!(HtmlBase, "base");
void_element!(HtmlMeta, "meta");
void_element!(HtmlLink, "link");

impl HtmlBase {
    text_attribute!(href, "href");
    text_attribute!(target, "target");
}

impl HtmlMeta {
    text_attribute!(name, "name");
    text_attribute!(content, "content");
    text_attribute!(charset, "charset");
    text_attribute!(http_equiv, "http-equiv");
}

impl HtmlLink {
    text_attribute!(rel, "rel");
    text_attribute!(href, "href");
    text_attribute!(media, "media");
    text_attribute!(r#type, "type");
}

impl HtmlScript {
    text_attribute!(src, "src");
    text_attribute!(r#type, "type");
}

impl HtmlSlot {
    text_attribute!(name, "name");
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlHtml {
    attributes: HtmlAttributes,
    children: Vec<Html>,
}

impl HtmlHtml {
    pub fn new() -> Self {
        Self {
            attributes: HtmlAttributes::new().lang("en"),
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

    pub fn attributes(&self) -> &HtmlAttributes {
        &self.attributes
    }

    pub fn attributes_mut(&mut self) -> &mut HtmlAttributes {
        &mut self.attributes
    }

    pub(crate) fn write_open(&self, output: &mut String) {
        output.push_str("<html");
        self.attributes.write(output);
        output.push('>');
    }
}

impl Default for HtmlHtml {
    fn default() -> Self {
        Self::new()
    }
}

impl ToHtml for HtmlHtml {
    fn to_html(self) -> Html {
        render_container("html", &self.attributes, &self.children)
    }
}

impl From<HtmlHtml> for Html {
    fn from(element: HtmlHtml) -> Self {
        element.to_html()
    }
}
