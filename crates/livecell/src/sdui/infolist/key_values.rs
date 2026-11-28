//! 键值对 entry：对象取值展开成一组 label 与值。数组或标量不是键值对，直接走空值占位。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::ElementKind;
use crate::sdui::value::cell_text;
use crate::sdui::{Html, HtmlDd, HtmlDl, HtmlDt, ToHtml};
use serde_json::Value;

/// 键值条目：对象的每个键渲染成一组 dt/dd，整体嵌在值所在的 `<dd>` 里；键的顺序跟随取值本身，schema 层不重排，键与值都经 `Html::text` 转义。
pub struct KeyValuesEntry {
    entry: Entry,
}

impl KeyValuesEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
        }
    }
}

impl InfolistEntry for KeyValuesEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let resolved = prepared.resolved();
        let Some(Value::Object(pairs)) = resolved.as_deref() else {
            return prepared.placeholder();
        };
        if pairs.is_empty() {
            return prepared.placeholder();
        }
        let mut list = HtmlDl::new().class(ElementKind::INFOLIST_KEY_VALUES.default_classes());
        for (key, value) in pairs {
            list = list
                .child(key_html(key))
                .child(value_html(&cell_text(Some(value))));
        }
        list.to_html()
    }
}

/// dt 与 dd 直接挂在键值 `<dl>` 下：主题按两列栅格排它们，中间多一层 wrapper 会让键列失去自适应宽度。
fn key_html(key: &str) -> Html {
    HtmlDt::new().child(Html::text(key)).to_html()
}

fn value_html(value: &str) -> Html {
    HtmlDd::new().child(Html::text(value)).to_html()
}

entry_builders!(KeyValuesEntry);
