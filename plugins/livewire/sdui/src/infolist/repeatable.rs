//! 可重复 entry：对象数组的每一项嵌套一个子 Infolist，子 entry 以该项为求值根。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::render::render_entry;
use super::InfolistEntry;
use crate::schema::ElementKind;
use crate::{Html, HtmlDiv, HtmlDl, ToHtml};
use serde_json::Value;

/// 可重复条目：取值是数组时，每一项渲染成一个嵌套 `<dl>`，子 entry 的取值路径相对该项
/// 而不是外层记录。取值不是数组或数组为空时走空值占位。
pub struct RepeatableEntry {
    entry: Entry,
    entries: Vec<Box<dyn InfolistEntry>>,
}

impl RepeatableEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            entries: Vec::new(),
        }
    }

    /// 追加一个子 entry。本方法遮蔽了 `InfolistEntry::entry`，取 chrome 用
    /// `InfolistEntry::entry(&value)` 这条完全限定路径。
    pub fn entry(mut self, entry: impl InfolistEntry) -> Self {
        self.entries.push(Box::new(entry));
        self
    }

    pub fn entries<E>(mut self, entries: impl IntoIterator<Item = E>) -> Self
    where
        E: InfolistEntry,
    {
        self.entries.extend(
            entries
                .into_iter()
                .map(|entry| Box::new(entry) as Box<dyn InfolistEntry>),
        );
        self
    }
}

impl InfolistEntry for RepeatableEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let resolved = prepared.resolved();
        let Some(Value::Array(items)) = resolved.as_deref() else {
            return prepared.placeholder();
        };
        if items.is_empty() {
            return prepared.placeholder();
        }
        let mut wrapper = HtmlDiv::new().class(ElementKind::INFOLIST_REPEATABLE.default_classes());
        for item in items {
            let item_ctx = prepared.ctx().for_record(item);
            let mut nested = HtmlDl::new().class(ElementKind::INFOLIST.default_classes());
            for entry in &self.entries {
                nested = nested.child(render_entry(entry.as_ref(), &item_ctx));
            }
            wrapper = wrapper.child(
                HtmlDiv::new()
                    .class(ElementKind::INFOLIST_REPEATABLE_ITEM.default_classes())
                    .child(nested),
            );
        }
        wrapper.to_html()
    }
}

entry_builders!(RepeatableEntry);
