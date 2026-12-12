use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::{ClosureCtx, ComponentEvent, ComponentOperation, RenderOperation, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn rows() -> Vec<Value> {
    (1..=7)
        .map(|id| {
            json!({
                "id": id,
                "name": format!("row {id}"),
                "status": if id % 2 == 0 { "closed" } else { "open" },
                "team": {"name": format!("team {id}")},
            })
        })
        .collect()
}

pub async fn users(per_page: u32) -> TableState {
    let mut state = TableState::new("users", Arc::new(MemoryRecords::new(rows())))
        .with_defaults(TableQuery::new().with_per_page(per_page));
    state.read_location("/users", None);
    state.load().await;
    state
}

pub fn update(target: &str, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"value": value.clone()}),
        operation: ComponentOperation::Update { value },
    }
}

/// 渲染上下文的持有者：field store 快照是求值根，选中集合与编辑值都从这里读回。
pub struct Render {
    errors: BTreeMap<String, Vec<String>>,
    state: Value,
    viewer: Viewer,
}

impl Render {
    pub fn new(state: Value) -> Self {
        Self {
            errors: BTreeMap::new(),
            state,
            viewer: Viewer::anonymous(),
        }
    }

    pub fn empty() -> Self {
        Self::new(json!({}))
    }

    pub fn ctx(&self) -> ClosureCtx<'_> {
        ClosureCtx::for_render(
            &self.errors,
            &self.state,
            &self.viewer,
            RenderOperation::Direct,
            false,
        )
    }
}

pub(crate) fn strip_kx_anchors(html: &str) -> String {
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("<!--") {
        no_comments.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if after.starts_with("kx:") || after.starts_with("/kx:") {
            if let Some(end) = after.find("-->") {
                rest = &after[end + 3..];
                continue;
            }
        }
        no_comments.push_str("<!--");
        rest = after;
    }
    no_comments.push_str(rest);
    let mut out = String::with_capacity(no_comments.len());
    let mut rest = no_comments.as_str();
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}

/// 展开态的开始标签；table-view.css 只在 `[aria-haspopup][aria-expanded="true"]` 时把固定格抬到浮层层级。
pub fn expanded_tags(html: &str) -> Vec<&str> {
    html.split('<')
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
        .filter(|tag| tag.contains("aria-expanded=\"true\""))
        .collect()
}
