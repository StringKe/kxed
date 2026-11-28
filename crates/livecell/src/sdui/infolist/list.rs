//! 列表 entry：把数组取值展开成一串 badge。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::ElementKind;
use crate::sdui::value::cell_text;
use crate::sdui::{Html, HtmlLi, HtmlUl, ToHtml};
use serde_json::Value;

/// 列表条目：数组的每一项渲染成一个 badge。非数组取值按单项处理，记录里少了一层数组时整条内容因此不会消失。
pub struct ListEntry {
    entry: Entry,
    limit: Option<usize>,
}

impl ListEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            limit: None,
        }
    }

    /// 最多渲染这么多项，其余折成一个 `+N` badge。
    pub fn limit(mut self, items: usize) -> Self {
        self.limit = Some(items);
        self
    }
}

impl InfolistEntry for ListEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let resolved = prepared.resolved();
        let items = items(resolved.as_deref());
        if items.is_empty() {
            return prepared.placeholder();
        }
        let shown = self.limit.unwrap_or(items.len()).min(items.len());
        let mut list = HtmlUl::new().class(ElementKind::INFOLIST_LIST.default_classes());
        for item in &items[..shown] {
            list = list.child(badge(Html::text(item)));
        }
        if shown < items.len() {
            let folded = format!("+{}", items.len() - shown);
            list = list.child(badge(Html::text(&folded)));
        }
        list.to_html()
    }
}

fn badge(body: Html) -> Html {
    HtmlLi::new()
        .class("kxed-badge")
        .data("variant", "light")
        .child(body)
        .to_html()
        .style(crate::sdui::display::display_style())
}

/// 空项在展开时丢弃：数组里的 null 会文本化成空串，留着只会渲染出一个空药丸。
fn items(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(values)) => values
            .iter()
            .map(|item| cell_text(Some(item)))
            .filter(|item| !item.is_empty())
            .collect(),
        other => {
            let text = cell_text(other);
            if text.is_empty() {
                Vec::new()
            } else {
                vec![text]
            }
        }
    }
}

entry_builders!(ListEntry);
