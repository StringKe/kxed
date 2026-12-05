//! 列表 entry：把数组取值展开成一串 badge。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::{ClosureCtx, ElementKind};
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
        let items = items(resolved.as_deref(), prepared.ctx());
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
fn items(value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Vec<String> {
    match value {
        Some(Value::Array(values)) => values
            .iter()
            .map(|item| item_text(Some(item), ctx))
            .filter(|item| !item.is_empty())
            .collect(),
        other => {
            let text = item_text(other, ctx);
            if text.is_empty() {
                Vec::new()
            } else {
                vec![text]
            }
        }
    }
}

fn item_text(value: Option<&Value>, ctx: &ClosureCtx<'_>) -> String {
    match value {
        Some(Value::Bool(flag)) => ctx.sdui(if *flag { "sdui-yes" } else { "sdui-no" }),
        other => cell_text(other),
    }
}

entry_builders!(ListEntry);

#[cfg(test)]
mod tests {
    use super::ListEntry;
    use crate::sdui::infolist::Infolist;
    use crate::sdui::schema::{ClosureCtx, SchemaComponent};
    use crate::Locale;
    use serde_json::json;

    #[test]
    fn renders_boolean_list_items_in_locale() {
        let record = json!({"flags": [true, false, "custom"]});
        let infolist = Infolist::make(record).entry(ListEntry::make("flags"));

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = infolist
            .render_schema(&ClosureCtx::empty().with_language(&zh, None))
            .into_string();
        assert!(zh_html.contains(">是</li>"), "{zh_html}");
        assert!(zh_html.contains(">否</li>"), "{zh_html}");
        assert!(!zh_html.contains(">true</li>"), "{zh_html}");

        let en = Locale::parse("en").unwrap();
        let en_html = infolist
            .render_schema(&ClosureCtx::empty().with_language(&en, None))
            .into_string();
        assert!(en_html.contains(">Yes</li>"), "{en_html}");
        assert!(en_html.contains(">No</li>"), "{en_html}");
    }
}
