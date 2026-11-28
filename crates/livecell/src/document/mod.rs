use crate::{elements::validate_name, escape_attribute, escape_text, Html, HtmlHtml};
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

#[cfg(test)]
mod tests;
mod theme;
pub use theme::{THEME_ATTRIBUTE, THEME_STORAGE_KEY};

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

    /// 是否为同步配色脚本 `assets/theme.js`：没有 runtime 的宿主页面只带它，跟随访客选过的明暗方案。
    pub fn is_theme_script(&self) -> bool {
        matches!(self, Self::Script { attributes, .. }
            if attributes.get("data-kxed-asset").is_some_and(|key| key.starts_with("script:file:assets/theme.js:")))
    }

    /// 单独渲染一个 head 元素，供没有页面连接、不经 `Document` 输出的宿主页面使用。
    pub fn to_html(&self) -> Result<String, DocumentError> {
        let attributes = match self {
            Self::Meta(attributes) | Self::Link(attributes) => attributes,
            Self::Script { attributes, .. } | Self::Style { attributes, .. } => attributes,
        };
        validate_attributes(attributes)?;
        let mut output = String::new();
        self.write(&mut output);
        Ok(output)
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
        output.push_str(self.content.rendered());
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
    /// `<body>` 自身的属性。深色模式辅助 class 与逐页 class 都写在这里，而不是塞进某个 slot：slot 是 body 的子元素，改不了 body 本身。
    pub body_attributes: BTreeMap<String, String>,
    pub body: Vec<Slot>,
}

impl Document {
    /// Livecell 挂载点，`validate` 唯一强制存在的 slot。
    pub const MAIN_SLOT: &'static str = "main";

    /// chrome slot 名。它们可选，缺席时页面就是一块裸内容；存在时按这里的名字定位，Panel 层与 Layout 因此不用各写一套字符串。
    pub const SIDEBAR_SLOT: &'static str = "sidebar";
    pub const TOPBAR_SLOT: &'static str = "topbar";
    pub const BREADCRUMB_SLOT: &'static str = "breadcrumb";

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
        output.push_str("</head><body");
        write_attributes(&mut output, &self.body_attributes);
        output.push('>');
        for slot in &self.body {
            slot.write(&mut output);
        }
        output.push_str("</body></html>");
        Ok(output)
    }

    pub fn slot(&self, name: &str) -> Option<&Slot> {
        self.body.iter().find(|slot| slot.name == name)
    }

    pub fn slot_mut(&mut self, name: &str) -> Option<&mut Slot> {
        self.body.iter_mut().find(|slot| slot.name == name)
    }

    /// 同名替换，否则插到 `before` 之前；`before` 不存在就追加到末尾。
    /// chrome 要排在 `main` 前面才有正确的阅读顺序与 tab 顺序。
    pub fn put_slot_before(&mut self, before: &str, slot: Slot) {
        let name = slot.name.clone();
        if let Some(existing) = self.slot_mut(&name) {
            *existing = slot;
            return;
        }
        match self
            .body
            .iter()
            .position(|candidate| candidate.name == before)
        {
            Some(index) => self.body.insert(index, slot),
            None => self.body.push(slot),
        }
    }

    pub fn set_body_attribute(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.body_attributes.insert(name.into(), value.into());
    }

    fn validate(&self) -> Result<(), DocumentError> {
        validate_attributes(&self.body_attributes)?;
        for tag in &self.head {
            if let Some(attributes) = match tag {
                HeadTag::Meta(attributes) | HeadTag::Link(attributes) => Some(attributes),
                HeadTag::Script { attributes, .. } => Some(attributes),
                HeadTag::Style { attributes, .. } => Some(attributes),
            } {
                validate_attributes(attributes)?;
            }
        }
        for (index, slot) in self.body.iter().enumerate() {
            validate_name(&slot.tag).map_err(|_| DocumentError::InvalidTag(slot.tag.clone()))?;
            validate_attributes(&slot.attributes)?;
            // 重名 slot 让按名定位变成「随便命中一个」，两个 main 更会渲染出两个挂载点、两份 data-livecell-page，浏览器 runtime 随即挂到错的那个上。
            if self.body[..index]
                .iter()
                .any(|prior| prior.name == slot.name)
            {
                return Err(DocumentError::DuplicateSlot(slot.name.clone()));
            }
        }
        let main = self
            .body
            .iter()
            .find(|slot| slot.name == Self::MAIN_SLOT)
            .ok_or(DocumentError::MissingMain)?;
        for name in [
            "data-livecell-page",
            "data-livecell-connection",
            "data-livecell-csrf",
            "data-livecell-revision",
            "data-livecell-endpoint",
        ] {
            if !main.attributes.contains_key(name) {
                return Err(DocumentError::MissingMainAttribute(name));
            }
        }
        Ok(())
    }
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentError {
    MissingMain,
    MissingMainAttribute(&'static str),
    InvalidTag(String),
    InvalidAttribute(String),
    DuplicateSlot(String),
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
