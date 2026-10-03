//! TreeSelect 的服务端取值边界：事件入口在应用前复核字段可编辑性，写入只经 `TreeState`；
//! 校验规则拒绝树里不存在的 id，挡住绕过事件直接写 `field:` 路径的值进入提交面。

use super::TreeSelect;
use crate::schema::{ClosureCtx, Rule};
use crate::tree::{value_ids, TreeEvent, TreeIndex, TreeState, ValueBinding};
use crate::{ComponentEvent, EventContext, RenderOperation};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(super) const RULE_KEY: &str = "tree_select";
const UNKNOWN_MESSAGE: &str = "The :attribute field contains an option that does not exist.";
const SINGLE_MESSAGE: &str = "The :attribute field accepts only one option.";

/// 按构造时的树登记可接受的 id。TreeSelect 与 `Table` 一样在每次渲染与事件时按当前状态重建，
/// 懒加载取回的节点因此在下一次构造时进入可接受集合。
pub(super) fn known_ids_rule(state: &TreeState) -> Rule {
    let known: Arc<BTreeSet<String>> = Arc::new(
        TreeIndex::new(state.nodes())
            .order()
            .iter()
            .cloned()
            .collect(),
    );
    let single = !state.is_multiple() && !state.is_checkable();
    Rule::custom_with_key(RULE_KEY, move |value, _ctx| {
        let Some(value) = value.filter(|value| !is_cleared(value)) else {
            return Ok(());
        };
        let Some(ids) = value_ids(value) else {
            return Err(UNKNOWN_MESSAGE.to_string());
        };
        if single && value.is_array() {
            return Err(SINGLE_MESSAGE.to_string());
        }
        if ids.iter().all(|id| known.contains(id)) && ids.len() == scalar_count(value) {
            Ok(())
        } else {
            Err(UNKNOWN_MESSAGE.to_string())
        }
    })
}

/// 清空后的取值：null、空串与空数组，是否必填由 `required` 判定。
fn is_cleared(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// 值里的标量个数：数组里混进对象或空串时与解析出的 id 个数对不上，同样按非法处理。
fn scalar_count(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Null => 0,
        _ => 1,
    }
}

impl TreeSelect {
    /// 组件 `event` 的入口。字段不可见、disabled 或 readonly 时，本字段与所属树的全部事件都不改变状态；
    /// 直接写字段路径的更新被改写回服务端当前值。其余事件交给 `TreeState`，它只接受树里存在的 id 并写回字段值。
    pub async fn handle(
        &self,
        state: &mut TreeState,
        event: &ComponentEvent,
        context: &mut EventContext<'_>,
    ) -> TreeEvent {
        let (path, editable) = {
            let errors = BTreeMap::new();
            let viewer = context.viewer().clone();
            let ctx = ClosureCtx::for_render(
                &errors,
                context.field_store(),
                &viewer,
                RenderOperation::Event,
                false,
            );
            let prepared = self.field.prepare(&ctx);
            let field_ctx = prepared.ctx();
            let editable = self.field.visible.get(&field_ctx)
                && !self.field.disabled.get(&field_ctx)
                && !self.field.readonly.get(&field_ctx);
            (prepared.name.clone(), editable)
        };
        let binding = ValueBinding {
            path,
            mode: self.mode(),
        };
        if !state.targets(event, Some(&binding)) {
            return TreeEvent::Ignored;
        }
        if !editable {
            if event.target == format!("field:{}", binding.path) {
                state.write_back(context, Some(&binding));
            }
            return TreeEvent::Unchanged;
        }
        state.handle_bound(event, context, Some(&binding)).await
    }
}
