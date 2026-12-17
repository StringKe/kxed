//! 测试辅助：弹窗面板只在 store 记为打开时渲染，断言面板内容的用例先把对应 key 记为打开。

use super::modal_open_field;
use crate::sdui::{ClosureCtx, RenderOperation, SchemaComponent, SchemaComponentExt, Viewer};
use serde_json::{Map, Value};

/// 把 `keys` 对应的弹窗记为打开的 store 片段，可并进用例自己的 state。
pub(crate) fn open_state(keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .map(|key| (modal_open_field(key), Value::Bool(true)))
            .collect::<Map<_, _>>(),
    )
}

/// 在 `keys` 对应弹窗已打开的页面上渲染组件。
pub(crate) fn render_open(component: &impl SchemaComponent, keys: &[&str]) -> String {
    let errors = std::collections::BTreeMap::new();
    let state = open_state(keys);
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    component.render_schema_to_string(&ctx)
}
