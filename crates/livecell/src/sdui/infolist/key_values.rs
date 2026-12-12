//! 键值对 entry：对象取值展开成一组 label 与值。数组或标量不是键值对，直接走空值占位。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::value::cell_text;
use crate::sdui::RenderSink;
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

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let resolved = prepared.resolved();
        let Some(Value::Object(pairs)) = resolved.as_deref() else {
            prepared.placeholder(sink);
            return;
        };
        if pairs.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        let ctx = prepared.ctx();
        sink.buf.push_static("<dl class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::INFOLIST_KEY_VALUES.default_classes());
        sink.buf.push_static("\">");
        for (key, value) in pairs {
            write_key(key, sink);
            write_value(value, ctx, sink);
        }
        sink.buf.push_static("</dl>");
    }
}

/// dt 与 dd 直接挂在键值 `<dl>` 下：主题按两列栅格排它们，中间多一层 wrapper 会让键列失去自适应宽度。
fn write_key(key: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<dt>");
    sink.buf.push_escaped(key);
    sink.buf.push_static("</dt>");
}

fn write_value(value: &Value, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<dd>");
    match value {
        Value::Null => write_muted_placeholder(sink),
        Value::Bool(flag) => {
            sink.buf
                .push_escaped(&ctx.sdui(if *flag { "sdui-yes" } else { "sdui-no" }));
        }
        other => {
            let text = cell_text(Some(other));
            if text.is_empty() {
                write_muted_placeholder(sink);
            } else {
                sink.buf.push_escaped(&text);
            }
        }
    }
    sink.buf.push_static("</dd>");
}

fn write_muted_placeholder(sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<span class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::INFOLIST_PLACEHOLDER.default_classes());
    sink.buf.push_static("\">—</span>");
}

entry_builders!(KeyValuesEntry);

#[cfg(test)]
mod tests {
    use super::KeyValuesEntry;
    use crate::sdui::infolist::Infolist;
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::SchemaComponentExt;
    use crate::Locale;
    use serde_json::json;

    #[test]
    fn renders_muted_placeholder_for_null_and_localized_bools() {
        let record = json!({"meta": {"enabled": true, "archived": false, "note": null}});
        let infolist = Infolist::make(record).entry(KeyValuesEntry::make("meta"));

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = infolist.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None));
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
        let en_html = infolist.render_schema_to_string(&ClosureCtx::empty().with_language(&en, None));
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
