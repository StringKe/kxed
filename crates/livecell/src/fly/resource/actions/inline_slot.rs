//! 将 `ResourceAction` 作为一等公民 `SchemaComponent` 嵌入字段插槽、分区头部、弹窗或抽屉，
//! 并在 Schema 收集模式下自动登记到宿主页面的 `ActionState` / `PageActions`。

use super::header_control::build_header_control;
use super::{ActionScope, ResourceAction};
use crate::fly::ResourceContract;
use crate::sdui::{
    ClosureCtx, RenderOperation, RenderSink, Schema, SchemaComponent, Viewer, cell_text,
    render_to_string,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

thread_local! {
    static ACTION_COLLECTOR: RefCell<Option<Vec<ResourceAction>>> = const { RefCell::new(None) };
}

fn record_inline_action(action: &ResourceAction) -> bool {
    ACTION_COLLECTOR.with(|cell| {
        let mut guard = cell.borrow_mut();
        if let Some(list) = guard.as_mut() {
            list.push(action.clone());
            true
        } else {
            false
        }
    })
}

/// 遍历 `Schema` 收集其中嵌入的所有 `ResourceAction` / `OperationAction`（按名称保序去重）。
pub(crate) fn collect_schema_actions(schema: &Schema) -> Vec<ResourceAction> {
    let prev = ACTION_COLLECTOR.with(|cell| cell.borrow_mut().replace(Vec::new()));
    let errors = BTreeMap::new();
    let empty = Value::Object(Default::default());
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &empty, &viewer, RenderOperation::Direct, false);
    let _ = render_to_string(|sink| schema.render_schema(&ctx, sink));
    let collected = ACTION_COLLECTOR
        .with(|cell| cell.borrow_mut().take())
        .unwrap_or_default();
    ACTION_COLLECTOR.with(|cell| *cell.borrow_mut() = prev);

    let mut seen = BTreeSet::new();
    let mut unique = Vec::new();
    for action in collected {
        if seen.insert(action.name().to_owned()) {
            unique.push(action);
        }
    }
    unique
}

/// 尽力收集资源详情页 `detail()` 中嵌入的动作；`detail()` 对空记录 panic 时安全返回空列表。
pub(crate) fn collect_detail_actions<R: ResourceContract>() -> Vec<ResourceAction> {
    catch_unwind(AssertUnwindSafe(|| R::detail(&json!({}))))
        .map(|schema| collect_schema_actions(&schema))
        .unwrap_or_default()
}

impl SchemaComponent for ResourceAction {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if record_inline_action(self) {
            return;
        }
        let method = self.method();
        match self.scope() {
            ActionScope::Page => {
                let control = build_header_control(self, method, self.key(None), Vec::new(), None);
                control.render_schema(ctx, sink);
            }
            ActionScope::Record => {
                let record_val = ctx.record().or_else(|| ctx.get(""));
                let raw_id = record_val
                    .and_then(|rec| rec.get("id"))
                    .map(|v| cell_text(Some(v)))
                    .filter(|s| !s.is_empty());
                let key = self.key(raw_id.as_deref());
                let args = raw_id.map(|id| vec![Value::String(id)]).unwrap_or_default();
                let projection = record_val.cloned().map(Arc::new);
                let control = build_header_control(self, method, key, args, projection);
                control.render_schema(ctx, sink);
            }
            ActionScope::Bulk => {
                let control = build_header_control(self, method, self.key(None), Vec::new(), None);
                control.render_schema(ctx, sink);
            }
        }
    }
}
