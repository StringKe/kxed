//! 键值对 entry：对象取值展开成一组 label 与值。数组或标量不是键值对，直接走空值占位。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use crate::sdui::RenderSink;
use crate::sdui::display::empty_text;
use crate::sdui::schema::{ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::value::cell_text;
use serde_json::Value;
use std::collections::BTreeMap;

/// 键值条目：对象的每个键渲染成一组 dt/dd，整体嵌在值所在的 `<dd>` 里；键的顺序跟随取值本身，schema 层不重排，键与值都经 `Html::text` 转义。
pub struct KeyValuesEntry {
    entry: Entry,
    parse_json: bool,
    key_labels: BTreeMap<String, String>,
}

impl KeyValuesEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            parse_json: false,
            key_labels: BTreeMap::new(),
        }
    }

    /// 允许自动解析 `Value::String` 形态的 JSON 对象；空串、非法 JSON 或非对象形状回退到空值占位。
    pub fn parse_json(mut self) -> Self {
        self.parse_json = true;
        self
    }

    /// 为键名配置展示标签（如将英文键映射为中文运营标签），未命中的键回退原键名。
    pub fn key_labels<K, V>(mut self, labels: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        self.key_labels
            .extend(labels.into_iter().map(|(k, v)| (k.into(), v.into())));
        self
    }

    /// 空值、空对象或无法解析时显示的占位文案（与 `placeholder` 写同一个槽位）。
    pub fn empty_placeholder(self, placeholder: impl IntoClosure<String>) -> Self {
        self.placeholder(placeholder)
    }
}

impl InfolistEntry for KeyValuesEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let resolved = prepared.resolved();
        let parsed_owned;
        let pairs = match resolved.as_deref() {
            Some(Value::Object(pairs)) => pairs,
            Some(Value::String(text)) if self.parse_json => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    prepared.placeholder(sink);
                    return;
                }
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(Value::Object(map)) => {
                        parsed_owned = map;
                        &parsed_owned
                    }
                    _ => {
                        prepared.placeholder(sink);
                        return;
                    }
                }
            }
            _ => {
                prepared.placeholder(sink);
                return;
            }
        };
        if pairs.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        let ctx = prepared.ctx();
        let class = ElementKind::INFOLIST_KEY_VALUES.default_classes();
        let rows = crate::Lazy::new(|sink: &mut RenderSink<'_>| {
            for (key, value) in pairs {
                let display_key = self
                    .key_labels
                    .get(key.as_str())
                    .map(String::as_str)
                    .unwrap_or(key.as_str());
                write_key(display_key, sink);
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
    use crate::Locale;
    use crate::sdui::SchemaComponentExt;
    use crate::sdui::infolist::Infolist;
    use crate::sdui::schema::ClosureCtx;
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

    #[test]
    fn parse_json_key_labels_and_empty_placeholder_render_expected_html() {
        let record = json!({
            "extra": "{\"timeout_ms\":3000,\"region\":\"ap-east-1\",\"legacy\":true}",
            "empty_json": "{}",
            "invalid_json": "not-json",
            "raw_only": "{\"a\":1}"
        });
        let infolist = Infolist::make(record)
            .entry(
                KeyValuesEntry::make("extra")
                    .parse_json()
                    .key_labels([("timeout_ms", "超时时间"), ("region", "区域")]),
            )
            .entry(
                KeyValuesEntry::make("empty_json")
                    .parse_json()
                    .empty_placeholder("暂无扩展参数"),
            )
            .entry(
                KeyValuesEntry::make("invalid_json")
                    .parse_json()
                    .empty_placeholder("格式无效"),
            )
            .entry(KeyValuesEntry::make("raw_only").empty_placeholder("未开启解析"));

        let zh = Locale::parse("zh-CN").unwrap();
        let html = crate::sdui::infolist::tests::strip_kx_anchors(
            &infolist.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None)),
        );
        assert!(html.contains("<dt>超时时间</dt><dd>3000</dd>"), "{html}");
        assert!(html.contains("<dt>区域</dt><dd>ap-east-1</dd>"), "{html}");
        assert!(html.contains("<dt>legacy</dt><dd>是</dd>"), "{html}");
        assert!(
            html.contains("<span class=\"kxed-infolist-placeholder\">暂无扩展参数</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"kxed-infolist-placeholder\">格式无效</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"kxed-infolist-placeholder\">未开启解析</span>"),
            "{html}"
        );
    }
}
