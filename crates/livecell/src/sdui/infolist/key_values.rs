//! 键值对 entry：对象取值展开成一组 label 与值。数组或标量不是键值对，直接走空值占位。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::display::empty_text;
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
        let class = ElementKind::INFOLIST_KEY_VALUES.default_classes();
        let rows = crate::Lazy::new(|sink: &mut RenderSink<'_>| {
            for (key, value) in pairs {
                write_key(key, sink);
                write_value(value, ctx, sink);
            }
        });
        sink.render(crate::view! {
            <dl class={class}>{&rows}</dl>
        });
    }
}

/// dt 与 dd 直接挂在键值 `<dl>` 下：主题按两列栅格排它们，中间多一层 wrapper 会让键列失去自适应宽度。
fn write_key(key: &str, sink: &mut RenderSink<'_>) {
    sink.render(crate::view! { <dt>{key}</dt> });
}

fn write_value(value: &Value, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let placeholder_class = ElementKind::INFOLIST_PLACEHOLDER.default_classes();
    let text = match value {
        Value::Null => None,
        Value::Bool(flag) => Some(ctx.sdui(if *flag { "sdui-yes" } else { "sdui-no" })),
        other => {
            let text = cell_text(Some(other));
            (!text.is_empty()).then_some(text)
        }
    };
    sink.render(crate::view! {
        <dd>
            @if let Some(text) = &text {
                {text}
            } else {
                <span class={placeholder_class}>{empty_text()}</span>
            }
        </dd>
    });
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
        let zh_html = crate::sdui::infolist::tests::strip_kx_anchors(
            &infolist.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None)),
        );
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
        let en_html = crate::sdui::infolist::tests::strip_kx_anchors(
            &infolist.render_schema_to_string(&ClosureCtx::empty().with_language(&en, None)),
        );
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
