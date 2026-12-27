pub(crate) use crate::sdui::strip_kx_anchors;
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::{ClosureCtx, ComponentEvent, ComponentOperation, RenderOperation, Viewer};
use serde_json::{Value, json};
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

/// 顶部筛选栏主行的字段段落；抽屉里的草稿副本排在按钮区之后。
pub fn bar_row(html: &str) -> &str {
    let (_, rest) = html
        .split_once("class=\"kxed-bar-filter-fields\"")
        .expect("bar fields");
    let (row, _) = rest
        .split_once("class=\"kxed-bar-filter-actions\"")
        .expect("bar actions");
    row
}

/// 展开态的开始标签；table-view.css 只在 `[aria-haspopup][aria-expanded="true"]` 时把固定格抬到浮层层级。
pub fn expanded_tags(html: &str) -> Vec<&str> {
    html.split('<')
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
        .filter(|tag| tag.contains("aria-expanded=\"true\""))
        .collect()
}
