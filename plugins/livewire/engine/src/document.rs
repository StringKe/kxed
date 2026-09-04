use crate::{elements::validate_name, escape_attribute, escape_text, Html, HtmlHtml};
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadTag {
    Meta(BTreeMap<String, String>),
    Link(BTreeMap<String, String>),
    Style {
        attributes: BTreeMap<String, String>,
        content: &'static str,
    },
    Script {
        attributes: BTreeMap<String, String>,
        content: Option<&'static str>,
    },
}

impl HeadTag {
    pub fn charset(value: impl Into<String>) -> Self {
        Self::Meta(BTreeMap::from([("charset".to_string(), value.into())]))
    }

    pub fn meta_name(name: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Meta(BTreeMap::from([
            ("content".to_string(), content.into()),
            ("name".to_string(), name.into()),
        ]))
    }

    pub fn link(rel: impl Into<String>, href: impl Into<String>) -> Self {
        Self::Link(BTreeMap::from([
            ("href".to_string(), href.into()),
            ("rel".to_string(), rel.into()),
        ]))
    }

    pub fn attributes_mut(&mut self) -> Option<&mut BTreeMap<String, String>> {
        match self {
            Self::Meta(attributes) | Self::Link(attributes) | Self::Script { attributes, .. } => {
                Some(attributes)
            }
            Self::Style { attributes, .. } => Some(attributes),
        }
    }

    fn write(&self, output: &mut String) {
        match self {
            Self::Meta(attributes) => write_void_tag(output, "meta", attributes),
            Self::Link(attributes) => write_void_tag(output, "link", attributes),
            Self::Style {
                attributes,
                content,
            } => {
                output.push_str("<style");
                write_attributes(output, attributes);
                output.push('>');
                output.push_str(&escape_raw_end_tag(content, "style", "\\3C "));
                output.push_str("</style>");
            }
            Self::Script {
                attributes,
                content,
            } => {
                output.push_str("<script");
                write_attributes(output, attributes);
                output.push('>');
                if let Some(content) = content {
                    output.push_str(&escape_raw_end_tag(content, "script", "\\x3c"));
                }
                output.push_str("</script>");
            }
        }
    }
}

fn escape_raw_end_tag(content: &str, tag: &str, escaped_less_than: &str) -> String {
    let lower = content.to_ascii_lowercase();
    let needle = format!("</{tag}");
    let mut output = String::with_capacity(content.len());
    let mut cursor = 0;
    while let Some(relative) = lower[cursor..].find(&needle) {
        let index = cursor + relative;
        output.push_str(&content[cursor..index]);
        output.push_str(escaped_less_than);
        cursor = index + 1;
    }
    output.push_str(&content[cursor..]);
    output
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub name: String,
    pub tag: String,
    pub attributes: BTreeMap<String, String>,
    pub content: Html,
}

impl Slot {
    pub fn new(name: impl Into<String>, tag: impl Into<String>, content: Html) -> Self {
        Self {
            name: name.into(),
            tag: tag.into(),
            attributes: BTreeMap::new(),
            content,
        }
    }

    pub fn attribute(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.attributes.insert(name.into(), value.into());
        self
    }

    fn write(&self, output: &mut String) {
        output.push('<');
        output.push_str(&self.tag);
        write_attributes(output, &self.attributes);
        output.push('>');
        output.push_str(self.content.as_str());
        output.push_str("</");
        output.push_str(&self.tag);
        output.push('>');
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub html: HtmlHtml,
    pub title: String,
    pub head: Vec<HeadTag>,
    pub body: Vec<Slot>,
}

impl Document {
    pub fn to_html(&self) -> Result<String, DocumentError> {
        self.validate()?;
        let mut output = String::from("<!doctype html>");
        self.html.write_open(&mut output);
        output.push_str("<head><title>");
        output.push_str(&escape_text(&self.title));
        output.push_str("</title>");
        for tag in &self.head {
            tag.write(&mut output);
        }
        output.push_str("</head><body>");
        for slot in &self.body {
            slot.write(&mut output);
        }
        output.push_str("</body></html>");
        Ok(output)
    }

    fn validate(&self) -> Result<(), DocumentError> {
        for tag in &self.head {
            if let Some(attributes) = match tag {
                HeadTag::Meta(attributes) | HeadTag::Link(attributes) => Some(attributes),
                HeadTag::Script { attributes, .. } => Some(attributes),
                HeadTag::Style { attributes, .. } => Some(attributes),
            } {
                validate_attributes(attributes)?;
            }
        }
        for slot in &self.body {
            validate_name(&slot.tag).map_err(|_| DocumentError::InvalidTag(slot.tag.clone()))?;
            validate_attributes(&slot.attributes)?;
        }
        let main = self
            .body
            .iter()
            .find(|slot| slot.name == "main")
            .ok_or(DocumentError::MissingMain)?;
        for name in [
            "data-livewire-page",
            "data-livewire-connection",
            "data-livewire-csrf",
            "data-livewire-revision",
            "data-livewire-endpoint",
        ] {
            if !main.attributes.contains_key(name) {
                return Err(DocumentError::MissingMainAttribute(name));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentError {
    MissingMain,
    MissingMainAttribute(&'static str),
    InvalidTag(String),
    InvalidAttribute(String),
}

impl Display for DocumentError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for DocumentError {}

fn write_void_tag(output: &mut String, name: &str, attributes: &BTreeMap<String, String>) {
    output.push('<');
    output.push_str(name);
    write_attributes(output, attributes);
    output.push('>');
}

fn write_attributes(output: &mut String, attributes: &BTreeMap<String, String>) {
    for (name, value) in attributes {
        output.push(' ');
        output.push_str(&escape_attribute(name));
        output.push_str("=\"");
        output.push_str(&escape_attribute(value));
        output.push('"');
    }
}

fn validate_attributes(attributes: &BTreeMap<String, String>) -> Result<(), DocumentError> {
    for name in attributes.keys() {
        validate_name(name).map_err(|_| DocumentError::InvalidAttribute(name.clone()))?;
    }
    Ok(())
}
