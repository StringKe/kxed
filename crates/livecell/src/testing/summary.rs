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
    use crate::{
        Html, HtmlForm, HtmlInput, LiveComponent, LivecellRuntime, RenderCtx, ToHtml, Viewer,
    };

    struct OrderForm;

    impl LiveComponent for OrderForm {
        fn render(&self, _ctx: RenderCtx<'_>) -> Html {
            HtmlForm::new()
                .data("livecell-submit", "save_order")
                .child(
                    HtmlInput::new()
                        .data("livecell-field", "sku")
                        .data("livecell-bind", "field:qty"),
                )
                .to_html()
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
}
