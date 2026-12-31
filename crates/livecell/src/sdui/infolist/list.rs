//! 列表 entry：把数组取值展开成一串 badge。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::value::{cell_text, css_color};
use crate::sdui::{RenderSink, push_style};
use serde_json::Value;

/// 列表条目：数组的每一项渲染成一个 badge。非数组取值按单项处理，记录里少了一层数组时整条内容因此不会消失。
pub struct ListEntry {
    entry: Entry,
    limit: Option<usize>,
    item_color: Option<ItemColor>,
}

type ItemColor = Box<dyn Fn(&Value, &ClosureCtx<'_>) -> String + Send + Sync>;

impl ListEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            limit: None,
            item_color: None,
        }
    }

    /// 按条目原值给胶囊文字前加色点；不是 `#hex` 或颜色名的返回值不画。
    pub fn item_color(
        mut self,
        color: impl Fn(&Value, &ClosureCtx<'_>) -> String + Send + Sync + 'static,
    ) -> Self {
        self.item_color = Some(Box::new(color));
        self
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

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let resolved = prepared.resolved();
        let items = items(resolved.as_deref(), prepared.ctx());
        if items.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        let shown = self.limit.unwrap_or(items.len()).min(items.len());
        let list_class = ElementKind::INFOLIST_LIST.default_classes();
        let folded = (shown < items.len()).then(|| format!("+{}", items.len() - shown));
        sink.render(crate::view! {
            <ul class={list_class}>
                @for (idx, (item, raw)) in items[..shown].iter().enumerate() key=idx {
                    @let dot = self
                        .item_color
                        .as_ref()
                        .map(|color| color(raw, prepared.ctx()))
                        .and_then(|value| css_color(&value).map(|color| color.to_string()));
                    @if let Some(dot) = &dot {
                        <li class="kxed-badge" data-variant="dot">
                            <span class="kxed-badge-dot" style=format!("--kxed-badge-dot-color:{dot}") aria-hidden="true"></span>
                            {item.as_str()}
                        </li>
                    } else {
                        <li class="kxed-badge" data-variant="light">{item.as_str()}</li>
                    }
                }
                @if let Some(folded) = &folded {
                    <li class="kxed-badge" data-variant="light">{folded}</li>
                }
            </ul>
        });
        push_style(sink, crate::sdui::display::display_style());
    }
}

/// 空项在展开时丢弃：数组里的 null 会文本化成空串，留着只会渲染出一个空药丸。
fn items<'a>(value: Option<&'a Value>, ctx: &ClosureCtx<'_>) -> Vec<(String, &'a Value)> {
    let values = match value {
        Some(Value::Array(values)) => values.as_slice(),
        Some(other) => std::slice::from_ref(other),
        None => &[],
    };
    values
        .iter()
        .map(|item| (item_text(Some(item), ctx), item))
        .filter(|(text, _)| !text.is_empty())
        .collect()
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
    use crate::Locale;
    use crate::sdui::SchemaComponentExt;
    use crate::sdui::infolist::Infolist;
    use crate::sdui::schema::ClosureCtx;
    use serde_json::json;

    #[test]
    fn item_color_draws_only_whitelisted_dots() {
        let record = json!({"tags": ["Slots", "Cards"]});
        let infolist =
            Infolist::make(record).entry(ListEntry::make("tags").item_color(|item, _| {
                match item.as_str() {
                    Some("Slots") => "#ffda80".to_string(),
                    _ => "red;position:fixed".to_string(),
                }
            }));
        let html = infolist.render_schema_to_string(&ClosureCtx::empty());
        assert!(
            html.contains("style=\"--kxed-badge-dot-color:#ffda80\""),
            "{html}"
        );
        assert_eq!(html.matches("kxed-badge-dot\"").count(), 1, "{html}");
        assert!(!html.contains("position:fixed"), "{html}");
    }

    #[test]
    fn renders_boolean_list_items_in_locale() {
        let record = json!({"flags": [true, false, "custom"]});
        let infolist = Infolist::make(record).entry(ListEntry::make("flags"));

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = crate::sdui::infolist::tests::strip_kx_anchors(
            &infolist.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None)),
        );
        assert!(zh_html.contains(">是</li>"), "{zh_html}");
        assert!(zh_html.contains(">否</li>"), "{zh_html}");
        assert!(!zh_html.contains(">true</li>"), "{zh_html}");

        let en = Locale::parse("en").unwrap();
        let en_html = crate::sdui::infolist::tests::strip_kx_anchors(
            &infolist.render_schema_to_string(&ClosureCtx::empty().with_language(&en, None)),
        );
        assert!(en_html.contains(">Yes</li>"), "{en_html}");
        assert!(en_html.contains(">No</li>"), "{en_html}");
    }
}
