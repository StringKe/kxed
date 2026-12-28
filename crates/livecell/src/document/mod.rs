use crate::{HtmlBuffer, RenderSsr, RenderSsrExt, is_safe_attr_name};
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

mod hooks;
#[cfg(test)]
mod tests;
mod theme;

pub use hooks::{DocumentHookMeta, DocumentHooks};
pub use kxed_utils::head::HeadTag;
pub(crate) use theme::DEFAULT_THEME_ATTRIBUTE;
pub use theme::{THEME_ATTRIBUTE, THEME_STORAGE_KEY};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub name: String,
    pub tag: String,
    pub attributes: BTreeMap<String, String>,
    pub content: String,
}

impl Slot {
    pub fn new(
        name: impl Into<String>,
        tag: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            tag: tag.into(),
            attributes: BTreeMap::new(),
            content: content.into(),
        }
    }

    pub fn from_view(
        name: impl Into<String>,
        tag: impl Into<String>,
        view: &impl RenderSsr,
    ) -> Self {
        Self::new(name, tag, view.render_to_string())
    }

    pub fn attribute(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.attributes.insert(name.into(), value.into());
        self
    }

    fn write(&self, output: &mut HtmlBuffer) {
        output.push_static("<");
        output.push_raw(&self.tag);
        write_attributes(output, &self.attributes);
        output.push_static(">");
        output.push_raw(&self.content);
        output.push_static("</");
        output.push_raw(&self.tag);
        output.push_static(">");
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// `<html>` 根元素属性（如 `lang`、`dir`、`data-kxed-theme`）。
    pub html_attributes: BTreeMap<String, String>,
    pub title: String,
    pub head: Vec<HeadTag>,
    /// `<body>` 自身的属性。深色模式辅助 class 与逐页 class 都写在这里，而不是塞进某个 slot：slot 是 body 的子元素，改不了 body 本身。
    pub body_attributes: BTreeMap<String, String>,
    pub body: Vec<Slot>,
    pub hooks: DocumentHooks,
}

impl Document {
    /// Livecell 挂载点，`validate` 唯一强制存在的 slot。
    pub const MAIN_SLOT: &'static str = "main";

    /// chrome slot 名。它们可选，缺席时页面就是一块裸内容；存在时按这里的名字定位，Panel 层与 Layout 因此不用各写一套字符串。
    pub const SIDEBAR_SLOT: &'static str = "sidebar";
    pub const TOPBAR_SLOT: &'static str = "topbar";
    pub const BREADCRUMB_SLOT: &'static str = "breadcrumb";

    pub fn to_html(&self) -> Result<String, DocumentError> {
        self.validate(true)?;
        Ok(self.render_unchecked())
    }

    /// 渲染无 WebSocket 挂载属性的静态 HTML 文档（不强制要求 `data-livecell-page` 等属性）。
    pub(crate) fn to_static_html(&self) -> Result<String, DocumentError> {
        self.validate(false)?;
        Ok(self.render_unchecked())
    }

    fn render_unchecked(&self) -> String {
        let mut html_attrs = kxed_view::AttrBag::new();
        for (name, value) in &self.html_attributes {
            html_attrs = html_attrs.attr(name.clone(), value.clone());
        }
        let mut body_attrs = kxed_view::AttrBag::new();
        for (name, value) in &self.body_attributes {
            body_attrs = body_attrs.attr(name.clone(), value.clone());
        }
        let mut head_str = String::new();
        self.hooks.write_head(&self.head, &mut head_str);
        let head_raw = kxed_view::PreEscaped(head_str);
        let body_inner = kxed_view::Lazy::new(|sink: &mut kxed_view::RenderSink<'_>| {
            self.hooks.write_body_start(sink.buf);
            for slot in &self.body {
                slot.write(sink.buf);
            }
            self.hooks.write_body_end(sink.buf);
        });
        crate::view! {
            <!DOCTYPE html>
            <html ..html_attrs>
                <head>
                    <title>{self.title.as_str()}</title>
                    {head_raw}
                </head>
                <body ..body_attrs>
                    {body_inner}
                </body>
            </html>
        }
        .render_to_clean_string()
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

    pub fn set_html_attribute(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.html_attributes.insert(name.into(), value.into());
    }

    pub fn set_body_attribute(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.body_attributes.insert(name.into(), value.into());
    }

    /// 写入或按唯一键覆盖一个 `<head>` 标签，规则见 [`HeadTag::upsert`]。
    pub fn upsert_head(&mut self, tag: HeadTag) {
        HeadTag::upsert(&mut self.head, tag);
    }

    /// 把一组 `<head>` 标签合并进文档，同名标签自动覆盖既有值，规则见 [`HeadTag::merge`]。
    pub fn merge_head(&mut self, tags: impl IntoIterator<Item = HeadTag>) {
        HeadTag::merge(&mut self.head, tags);
    }

    fn validate(&self, require_livecell_main: bool) -> Result<(), DocumentError> {
        validate_attributes(&self.html_attributes)?;
        validate_attributes(&self.body_attributes)?;
        for tag in &self.head {
            validate_attributes(tag.attributes())?;
        }
        for (index, slot) in self.body.iter().enumerate() {
            if !is_valid_tag_name(&slot.tag) {
                return Err(DocumentError::InvalidTag(slot.tag.clone()));
            }
            validate_attributes(&slot.attributes)?;
            // 重名 slot 让按名定位变成「随便命中一个」，两个 main 更会渲染出两个挂载点、两份 data-livecell-page，浏览器 runtime 随即挂到错的那个上。
            if self.body[..index]
                .iter()
                .any(|prior| prior.name == slot.name)
            {
                return Err(DocumentError::DuplicateSlot(slot.name.clone()));
            }
        }
        if !require_livecell_main {
            return Ok(());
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

fn write_attributes(output: &mut HtmlBuffer, attributes: &BTreeMap<String, String>) {
    for (name, value) in attributes {
        output.push_static(" ");
        output.push_attr_escaped(name);
        output.push_static("=\"");
        output.push_attr_escaped(value);
        output.push_static("\"");
    }
}

fn is_valid_tag_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_alphabetic()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'-')
}

fn validate_attributes(attributes: &BTreeMap<String, String>) -> Result<(), DocumentError> {
    for name in attributes.keys() {
        if !is_safe_attr_name(name) {
            return Err(DocumentError::InvalidAttribute(name.clone()));
        }
    }
    Ok(())
}
