use crate::sdui::{ClosureCtx, ComponentEvent, ComponentOperation, RenderOperation, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// 渲染上下文的持有者：field store 快照是求值根，闭包与授权判定都从这里读。
pub struct Render {
    errors: BTreeMap<String, Vec<String>>,
    state: Value,
    viewer: Viewer,
}

impl Render {
    pub fn empty() -> Self {
        Self {
            errors: BTreeMap::new(),
            state: json!({}),
            viewer: Viewer::anonymous(),
        }
    }

    pub fn as_viewer(viewer: Viewer) -> Self {
        Self {
            errors: BTreeMap::new(),
            state: json!({}),
            viewer,
        }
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

pub fn update(target: &str, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({ "value": value.clone() }),
        operation: ComponentOperation::Update { value },
    }
}
