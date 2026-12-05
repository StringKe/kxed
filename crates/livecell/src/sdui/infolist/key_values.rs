//! 键值对 entry：对象取值展开成一组 label 与值。数组或标量不是键值对，直接走空值占位。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::value::cell_text;
use crate::sdui::{Html, HtmlDd, HtmlDl, HtmlDt, HtmlSpan, ToHtml};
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
        let ctx = prepared.ctx();
        let mut list = HtmlDl::new().class(ElementKind::INFOLIST_KEY_VALUES.default_classes());
        for (key, value) in pairs {
            list = list.child(key_html(key)).child(value_html(value, ctx));
        }
        list.to_html()
    }
}

/// dt 与 dd 直接挂在键值 `<dl>` 下：主题按两列栅格排它们，中间多一层 wrapper 会让键列失去自适应宽度。
fn key_html(key: &str) -> Html {
    HtmlDt::new().child(Html::text(key)).to_html()
}

fn value_html(value: &Value, ctx: &ClosureCtx<'_>) -> Html {
    let body = match value {
        Value::Null => muted_placeholder(),
        Value::Bool(flag) => Html::text(&ctx.sdui(if *flag { "sdui-yes" } else { "sdui-no" })),
        other => {
            let text = cell_text(Some(other));
            if text.is_empty() {
                muted_placeholder()
            } else {
                Html::text(&text)
            }
        }
    };
    HtmlDd::new().child(body).to_html()
}

fn muted_placeholder() -> Html {
    HtmlSpan::new()
        .class(ElementKind::INFOLIST_PLACEHOLDER.default_classes())
        .child(Html::text("—"))
        .to_html()
}

entry_builders!(KeyValuesEntry);

#[cfg(test)]
mod tests {
    use super::KeyValuesEntry;
    use crate::sdui::infolist::Infolist;
    use crate::sdui::schema::{ClosureCtx, SchemaComponent};
    use crate::Locale;
    use serde_json::json;

    #[test]
    fn renders_muted_placeholder_for_null_and_localized_bools() {
        let record = json!({"meta": {"enabled": true, "archived": false, "note": null}});
        let infolist = Infolist::make(record).entry(KeyValuesEntry::make("meta"));

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = infolist
            .render_schema(&ClosureCtx::empty().with_language(&zh, None))
            .into_string();
        assert!(zh_html.contains("<dt>enabled</dt><dd>是</dd>"), "{zh_html}");
        assert!(
            zh_html.contains("<dt>archived</dt><dd>否</dd>"),
            "{zh_html}"
        );
        assert!(
            zh_html.contains(
                "<dt>note</dt><dd><span class=\"kxed-infolist-placeholder\">—</span></dd>"
            ),
            "{zh_html}"
        );

        let en = Locale::parse("en").unwrap();
        let en_html = infolist
            .render_schema(&ClosureCtx::empty().with_language(&en, None))
            .into_string();
        assert!(
            en_html.contains("<dt>enabled</dt><dd>Yes</dd>"),
            "{en_html}"
        );
        assert!(
            en_html.contains("<dt>archived</dt><dd>No</dd>"),
            "{en_html}"
        );
    }
}
