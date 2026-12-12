//! 地址 entry：取值本身就是外发地址，渲染成链接。地址过 `is_safe_href` 白名单，被拒时退回纯文本，记录里的 `javascript:` 因此不会变成一次点击即执行。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::value::truncate;
use crate::sdui::RenderSink;

/// 地址条目。链接文字默认就是地址本身，`link_text` 覆盖这条规则；是否新开标签页复用 chrome 的 `open_in_new_tab`。
pub struct UrlEntry {
    entry: Entry,
    text: Option<Closure<String>>,
    limit: Option<usize>,
}

impl UrlEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            text: None,
            limit: None,
        }
    }

    pub fn link_text(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// 只截断展示文字，href 仍是完整地址。
    pub fn limit(mut self, characters: usize) -> Self {
        self.limit = Some(characters);
        self
    }
}

impl InfolistEntry for UrlEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let href = prepared.state();
        if href.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        let mut text = match &self.text {
            Some(text) => text.get(prepared.ctx()),
            None => href.clone(),
        };
        if let Some(limit) = self.limit {
            text = truncate(&text, limit);
        }
        if !crate::sdui::url::is_safe_href(&href) {
            prepared.text_or_placeholder(&text, sink);
            return;
        }
        let entry = prepared.entry();
        if entry.url.is_some() {
            // chrome 的 url 已经会把整块内容包成链接，这里再包一层就是 <a> 里嵌 <a>。
            sink.buf.push_escaped(&text);
            return;
        }
        sink.buf.push_static("<a class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::INFOLIST_URL.default_classes());
        sink.buf.push_static("\"");
        if entry.open_in_new_tab {
            sink.buf.push_static(" href=\"");
            sink.buf.push_attr_escaped(&href);
            sink.buf
                .push_static("\" rel=\"noopener noreferrer\" target=\"_blank\">");
        } else {
            sink.buf
                .push_static(" data-livecell-navigate=\"\" href=\"");
            sink.buf.push_attr_escaped(&href);
            sink.buf.push_static("\">");
        }
        sink.buf.push_escaped(&text);
        sink.buf.push_static("</a>");
    }
}

entry_builders!(UrlEntry);
