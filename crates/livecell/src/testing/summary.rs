//! 面向测试与编码 AI 代理的紧凑交互摘要：提取当前挂载页面的 Rust 组件类型名、可写字段路径、可调动作与错误详情。

use super::LiveTest;
use crate::Effect;
use std::collections::BTreeSet;
use std::fmt::Write;

impl LiveTest<'_> {
    /// 当前活跃页面组件的 Rust 类型路径（如 `my_app::pages::OrdersPage`）；页面已摘除时为 `None`。
    pub fn component_name(&self) -> Option<&'static str> {
        self.runtime.page_component(&self.page)
    }

    /// 紧凑输出当前页面的组件类型名、可写字段名、提交/更新动作以及最近一次错误，供排障与快照核验使用。
    pub fn interaction_summary(&self) -> String {
        let mut out = String::new();
        let component = self.component_name().unwrap_or("<detached>");
        let _ = writeln!(out, "component: {component}");
        let fields = collect_attr_values(&self.html, "data-livecell-field=\"")
            .into_iter()
            .chain(collect_attr_values(
                &self.html,
                "data-livecell-bind=\"field:",
            ))
            .collect::<BTreeSet<_>>();
        let actions = collect_attr_values(&self.html, "data-livecell-submit=\"")
            .into_iter()
            .chain(collect_attr_values(&self.html, "data-livecell-update=\""))
            .collect::<BTreeSet<_>>();
        let _ = writeln!(
            out,
            "fields: [{}]",
            fields.into_iter().collect::<Vec<_>>().join(", ")
        );
        let _ = writeln!(
            out,
            "actions: [{}]",
            actions.into_iter().collect::<Vec<_>>().join(", ")
        );
        if let Some(error) = self.last.as_ref().and_then(|last| last.error.as_ref()) {
            let _ = writeln!(out, "command_error: {} ({})", error.code, error.message);
        }
        for effect in self.effects() {
            if let Effect::Validation { errors } = effect {
                let _ = writeln!(out, "validation_errors: {errors}");
            }
        }
        out
    }

    /// 按 DOM 实际出现顺序输出页面结构摘要（标题层级、主题/关联页签、区块、表格、详情条目与表单字段次序），
    /// 用于检测标题缺失、区块增删与字段顺序变化（弥补 `interaction_summary` 排序去重后的盲区）。
    pub fn layout_summary(&self) -> String {
        let mut out = String::new();
        let component = self.component_name().unwrap_or("<detached>");
        let _ = writeln!(out, "component: {component}");
        for item in scan_layout_items(&self.html) {
            let _ = writeln!(out, "{item}");
        }
        out
    }
}

fn scan_layout_items(html: &str) -> Vec<String> {
    let mut items = Vec::new();
    let bytes = html.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let Some(rel_lt) = html[i..].find('<') else {
            break;
        };
        let start = i + rel_lt;
        let Some(rel_gt) = html[start..].find('>') else {
            break;
        };
        let end = start + rel_gt;
        let tag_content = &html[start + 1..end];
        i = end + 1;

        if tag_content.starts_with('/') || tag_content.starts_with('!') {
            continue;
        }
        let tag_name = tag_content
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();

        match tag_name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "legend" => {
                if let Some((text, next_i)) = read_element_text(html, i, &tag_name) {
                    if !text.is_empty() {
                        items.push(format!("heading({tag_name}): {text}"));
                    }
                    i = next_i;
                }
            }
            "dt" => {
                if let Some((text, next_i)) = read_element_text(html, i, "dt") {
                    if !text.is_empty() {
                        items.push(format!("entry: {text}"));
                    }
                    i = next_i;
                }
            }
            "a" | "button" if attr_value(tag_content, "role") == Some("tab") => {
                let selected = attr_value(tag_content, "aria-selected") == Some("true");
                let slug = attr_value(tag_content, "data-kxed-view-tab")
                    .or_else(|| attr_value(tag_content, "data-kxed-relation"))
                    .or_else(|| attr_value(tag_content, "data-kxed-tab"));
                let (text, next_i) =
                    read_element_text(html, i, &tag_name).unwrap_or((String::new(), i));
                i = next_i;
                let prefix = if selected { "tab[active]" } else { "tab" };
                match slug {
                    Some(slug) if !text.is_empty() => {
                        items.push(format!("{prefix}: {text} ({slug})"))
                    }
                    Some(slug) => items.push(format!("{prefix}: ({slug})")),
                    None if !text.is_empty() => items.push(format!("{prefix}: {text}")),
                    None => {}
                }
            }
            "table" => {
                items.push("table".to_owned());
            }
            _ => {
                if let Some(block) = attr_value(tag_content, "data-kxed-view-block") {
                    items.push(format!("block: {block}"));
                } else if tag_name == "section"
                    || attr_value(tag_content, "class")
                        .is_some_and(|c| c.split_whitespace().any(|w| w == "kxed-section"))
                {
                    items.push("section".to_owned());
                }
                if let Some(field) = attr_value(tag_content, "data-livecell-field").or_else(|| {
                    attr_value(tag_content, "data-livecell-bind")
                        .and_then(|v| v.strip_prefix("field:"))
                }) {
                    if !field.is_empty() {
                        items.push(format!("field: {field}"));
                    }
                }
            }
        }
    }
    items
}

fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let at = tag.find(&needle)?;
    let after = &tag[at + needle.len()..];
    let end = after.find('"')?;
    Some(after[..end].trim())
}

fn read_element_text(html: &str, from: usize, tag: &str) -> Option<(String, usize)> {
    let close = format!("</{tag}>");
    let rel = html[from..].find(&close)?;
    let inner = &html[from..from + rel];
    let text = strip_tags(inner);
    Some((text, from + rel + close.len()))
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_attr_values(html: &str, prefix: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find(prefix) {
        let after = &rest[at + prefix.len()..];
        if let Some(end) = after.find('"') {
            let value = after[..end].trim();
            if !value.is_empty() {
                found.push(value.to_owned());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use crate::{LiveComponent, LivecellRuntime, RenderCtx, Viewer, view};

    struct OrderForm;

    impl LiveComponent for OrderForm {
        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            view! {
                <form data-livecell-submit="save_order">
                    <input data-livecell-field="sku" data-livecell-bind="field:qty" />
                </form>
            }
        }
    }

    #[tokio::test]
    async fn interaction_summary_reports_component_type_fields_and_actions() {
        let runtime = LivecellRuntime::default();
        runtime.page("/orders/new", || OrderForm).unwrap();
        let page = runtime
            .test("/orders/new", Viewer::anonymous())
            .await
            .unwrap();
        assert!(page.component_name().unwrap().ends_with("OrderForm"));
        let summary = page.interaction_summary();
        assert!(summary.contains("OrderForm"), "{summary}");
        assert!(summary.contains("fields: [qty, sku]"), "{summary}");
        assert!(summary.contains("actions: [save_order]"), "{summary}");
    }

    struct GroupedLayout;
    impl LiveComponent for GroupedLayout {
        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            view! {
                <section>
                    <h2>"基本信息"</h2>
                    <input data-livecell-field="name" />
                </section>
                <section>
                    <h2>"规格"</h2>
                    <input data-livecell-field="weight" />
                </section>
            }
        }
    }

    struct FlatSwappedLayout;
    impl LiveComponent for FlatSwappedLayout {
        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            view! {
                <input data-livecell-field="weight" />
                <input data-livecell-field="name" />
            }
        }
    }

    #[tokio::test]
    async fn layout_summary_detects_missing_headings_removed_sections_and_swapped_fields() {
        let runtime = LivecellRuntime::default();
        runtime.page("/grouped", || GroupedLayout).unwrap();
        runtime.page("/flat", || FlatSwappedLayout).unwrap();

        let grouped = runtime.test("/grouped", Viewer::anonymous()).await.unwrap();
        let flat = runtime.test("/flat", Viewer::anonymous()).await.unwrap();

        // interaction_summary 对标题缺失与字段顺序调换不敏感；layout_summary 必须能检出差异。
        assert_eq!(
            grouped
                .interaction_summary()
                .lines()
                .skip(1)
                .collect::<Vec<_>>(),
            flat.interaction_summary()
                .lines()
                .skip(1)
                .collect::<Vec<_>>()
        );

        let grouped_layout = grouped.layout_summary();
        let flat_layout = flat.layout_summary();
        assert_ne!(grouped_layout, flat_layout);
        assert!(
            grouped_layout.contains("heading(h2): 基本信息"),
            "{grouped_layout}"
        );
        assert!(
            grouped_layout.contains("heading(h2): 规格"),
            "{grouped_layout}"
        );
        assert!(!flat_layout.contains("heading(h2)"), "{flat_layout}");
        assert!(
            grouped_layout.find("field: name") < grouped_layout.find("field: weight"),
            "{grouped_layout}"
        );
        assert!(
            flat_layout.find("field: weight") < flat_layout.find("field: name"),
            "{flat_layout}"
        );
    }
}
