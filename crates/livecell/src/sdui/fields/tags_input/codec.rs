use crate::sdui::CloseVariant;
use crate::sdui::schema::{ElementKind, Size};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, view};
use serde_json::Value;

const TAGS_CLEAR: ElementKind = ElementKind::new("kxed-tags-clear");

#[derive(Clone, Default)]
pub(super) struct DelimitedConfig {
    pub(super) separator: Option<String>,
    pub(super) lines: bool,
    pub(super) unique: bool,
}

impl DelimitedConfig {
    pub(super) fn is_enabled(&self) -> bool {
        self.lines || self.separator.is_some()
    }

    pub(super) fn output_separator(&self) -> &str {
        if self.lines {
            "\n"
        } else {
            self.separator.as_deref().unwrap_or(",")
        }
    }

    pub(super) fn split_text(&self, text: &str) -> Vec<String> {
        if self.lines {
            return text
                .lines()
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect();
        }
        let Some(sep) = self.separator.as_deref().filter(|sep| !sep.is_empty()) else {
            return Vec::new();
        };
        text.split(sep)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

// 清除键保持可聚焦：有键盘替代操作（输入框里的 Backspace 一次删掉末项）后照 Mantine 改成 tabindex -1 加 aria-hidden。
pub(super) fn render_clear_button(
    target: &str,
    label: &str,
    size: Size,
    sink: &mut RenderSink<'_>,
) {
    let extra = AttrBag::new()
        .class(TAGS_CLEAR.default_classes())
        .data("livecell-click", crate::sdui::FIELD_SELECT)
        .data(
            "livecell-params",
            serde_json::json!([target, []]).to_string(),
        );
    crate::sdui::close_button(label, size, CloseVariant::Transparent, extra).render_to(sink);
}

/// 删除带上 tag 本身作为身份：tag 集合里值就是条目，页面没有逐个改 tag 的控件；同一次渲染上先删了前面的 tag，这个下标已经指向别的 tag。
/// `remove_label` 为 None（禁用或只读）时不出移除键。
pub(super) fn render_tag(
    name: &str,
    target: &str,
    index: usize,
    value: &str,
    remove_label: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let key = format!("tag:{name}:{index}");
    sink.render(view! {
        <span class={ElementKind::TAG.default_classes()} data-livecell-key={&key}>
            {value}
            {remove_label.map(|remove_label| Lazy::new(move |s| {
                let params = serde_json::to_string(&[
                    Value::from(target),
                    Value::from(index),
                    Value::from(value),
                ])
                .expect("tag remove params serialize");
                // 照 Mantine Pill 不进 Tab 序：输入框里的值就是全部标签文字，键盘直接删改。
                let extra = AttrBag::new()
                    .class(ElementKind::TAG_CLOSE.default_classes())
                    .aria("hidden", "true")
                    .tabindex(-1)
                    .data("livecell-click", crate::sdui::FIELD_REMOVE)
                    .data("livecell-params", params);
                crate::sdui::close_button(remove_label, Size::Md, CloseVariant::Transparent, extra)
                    .render_to(s);
            }))}
        </span>
    });
}

pub(super) fn extract_tags_for_validation(
    value: Option<&Value>,
    cfg: &DelimitedConfig,
) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|item| item.trim().to_owned())
            .collect(),
        Some(Value::String(text)) if cfg.is_enabled() => cfg.split_text(text),
        _ => Vec::new(),
    }
}

pub(super) fn dehydrate_delimited(raw: Option<&Value>, cfg: &DelimitedConfig) -> Value {
    let raw_tags = match raw {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|item| item.trim().to_owned())
            .filter(|item| !item.is_empty())
            .collect(),
        Some(Value::String(text)) => cfg.split_text(text),
        Some(other) => return other.clone(),
    };
    let mut tags = Vec::with_capacity(raw_tags.len());
    for tag in raw_tags {
        if cfg.unique && tags.contains(&tag) {
            continue;
        }
        tags.push(tag);
    }
    Value::String(tags.join(cfg.output_separator()))
}
