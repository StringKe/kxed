//! 分页的合同：折叠后的页码序列、边界页禁用、条数切换后的页码钳制、事件应用后的状态与 URL 往返。断言基于公开 API 与渲染出的 HTML。

mod events;
mod range;
mod render;

use crate::sdui::pagination::PaginationState;
use crate::sdui::{ComponentEvent, ComponentOperation};
use serde_json::{json, Value};

/// 95 条记录、每页 10 条，可切到 10、20、50。
fn orders() -> PaginationState {
    PaginationState::new("orders")
        .with_per_page(10)
        .per_page_options([10, 20, 50])
        .with_total(95)
}

fn call(target: &str, params: Vec<Value>) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"params": params.clone()}),
        operation: ComponentOperation::Call {
            params,
            metadata: Value::Null,
        },
    }
}

fn update(target: &str, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"value": value.clone()}),
        operation: ComponentOperation::Update { value },
    }
}

/// 按出现顺序读出渲染的页码按钮与省略号：页码写成数字，省略号写成 `...`。
fn rendered_sequence(html: &str) -> Vec<String> {
    let page = "aria-label=\"Page ";
    let gap = "class=\"kxed-pagination-ellipsis\"";
    let mut found: Vec<(usize, String)> = html
        .match_indices(page)
        .map(|(at, _)| {
            let rest = &html[at + page.len()..];
            (at, rest[..rest.find('"').expect("label end")].to_string())
        })
        .collect();
    found.extend(
        html.match_indices(gap)
            .map(|(at, _)| (at, "...".to_string())),
    );
    found.sort_by_key(|(at, _)| *at);
    found.into_iter().map(|(_, item)| item).collect()
}

/// 某个可访问名称所在控件的开始标签。
fn control_tag<'a>(html: &'a str, label: &str) -> &'a str {
    let marker = format!("aria-label=\"{label}\"");
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("control {label} missing\n{html}"));
    let start = html[..at].rfind('<').expect("tag start");
    let end = at + html[at..].find('>').expect("tag end");
    &html[start..end]
}
