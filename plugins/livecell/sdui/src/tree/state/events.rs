//! 树的 wire 事件：`$tree.<名>.$toggle|$expand|$collapse|$select|$check|$move` 结构化调用，
//! 以及 `field:$tree.<名>.search` 等字段更新。目标不属于本树一律 Ignored。

use super::sync::{id_text, ids, ValueBinding, ValueMode, MAX_SEARCH_CHARS};
use super::{
    DropPosition, TreeMove, TreeState, KEY_CHECKED, KEY_EXPANDED, KEY_SEARCH, KEY_SELECTED,
};
use crate::tree::check::toggle_check;
use crate::tree::index::TreeIndex;
use crate::tree::node::find;
use crate::{ComponentEvent, ComponentOperation, EventContext, Viewer};
use serde_json::Value;

/// 一条事件对这棵树的意义。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeEvent {
    /// 目标不属于本树，调用方必须原样放行给其他组件。
    Ignored,
    /// 属于本树但没有改变状态：节点不存在、被禁用或该能力未开启。
    Unchanged,
    Changed,
    /// 一次已复核的拖拽提议。状态没有变化，应用接受时调用 `TreeState::apply_move`。
    Move(TreeMove),
}

impl TreeEvent {
    pub const fn is_applied(&self) -> bool {
        !matches!(self, Self::Ignored)
    }
}

enum TreeOp {
    Toggle(String),
    Expand(String),
    Collapse(String),
    Select(String),
    Check(String),
    Move(String, String, DropPosition),
    Search(String),
    Replace(&'static str, Value),
    Value(Value),
}

impl TreeState {
    /// 组件 `event` 的入口：应用事件，需要时经 loader 取子节点，最后把集合写回 store。
    pub async fn handle(
        &mut self,
        event: &ComponentEvent,
        context: &mut EventContext<'_>,
    ) -> TreeEvent {
        self.handle_bound(event, context, None).await
    }

    pub(crate) async fn handle_bound(
        &mut self,
        event: &ComponentEvent,
        context: &mut EventContext<'_>,
        binding: Option<&ValueBinding>,
    ) -> TreeEvent {
        let Some(operation) = self.parse(event, binding) else {
            return TreeEvent::Ignored;
        };
        let store = context.field_store();
        self.adopt(|path| crate::store::get_path(store, path), binding);
        let viewer = context.viewer().clone();
        let outcome = self.apply(operation, &viewer, binding).await;
        if matches!(outcome, TreeEvent::Changed | TreeEvent::Unchanged) {
            self.write_back(context, binding);
        }
        outcome
    }

    /// 事件是否属于本树或绑定的字段，不改变任何状态。
    pub(crate) fn targets(&self, event: &ComponentEvent, binding: Option<&ValueBinding>) -> bool {
        self.parse(event, binding).is_some()
    }

    fn parse(&self, event: &ComponentEvent, binding: Option<&ValueBinding>) -> Option<TreeOp> {
        let root = self.field_root();
        match &event.operation {
            ComponentOperation::Update { value } => {
                let path = event.target.strip_prefix("field:")?;
                if binding.is_some_and(|binding| binding.path == path) {
                    return Some(TreeOp::Value(value.clone()));
                }
                let key = path.strip_prefix(root.as_str())?.strip_prefix('.')?;
                match key {
                    KEY_SEARCH => Some(TreeOp::Search(search_text(value))),
                    KEY_EXPANDED => Some(TreeOp::Replace(KEY_EXPANDED, value.clone())),
                    KEY_SELECTED => Some(TreeOp::Replace(KEY_SELECTED, value.clone())),
                    KEY_CHECKED => Some(TreeOp::Replace(KEY_CHECKED, value.clone())),
                    _ => None,
                }
            }
            ComponentOperation::Call { params, .. } => {
                let operation = event
                    .target
                    .strip_prefix(root.as_str())?
                    .strip_prefix(".$")?;
                let id = params.first().and_then(id_text)?;
                Some(match operation {
                    "toggle" => TreeOp::Toggle(id),
                    "expand" => TreeOp::Expand(id),
                    "collapse" => TreeOp::Collapse(id),
                    "select" => TreeOp::Select(id),
                    "check" => TreeOp::Check(id),
                    "move" => {
                        let target = params.get(1).and_then(id_text)?;
                        let position = DropPosition::parse(params.get(2)?.as_str()?)?;
                        TreeOp::Move(id, target, position)
                    }
                    _ => return None,
                })
            }
        }
    }

    async fn apply(
        &mut self,
        operation: TreeOp,
        viewer: &Viewer,
        binding: Option<&ValueBinding>,
    ) -> TreeEvent {
        let index = TreeIndex::new(&self.nodes);
        match operation {
            TreeOp::Toggle(id) if self.expanded.contains(&id) && index.is_loaded(&id) => {
                self.collapse(&id)
            }
            TreeOp::Toggle(id) | TreeOp::Expand(id) => self.expand(&id, viewer).await,
            TreeOp::Collapse(id) => self.collapse(&id),
            TreeOp::Select(id)
                if binding.is_some_and(|binding| matches!(binding.mode, ValueMode::Checked(_))) =>
            {
                self.check(&index, &id)
            }
            TreeOp::Select(id) => self.select(&index, &id, binding.is_some()),
            TreeOp::Check(id) => self.check(&index, &id),
            TreeOp::Move(id, target, position) => {
                match self.validate_move(&id, &target, position) {
                    Some(proposal) => TreeEvent::Move(proposal),
                    None => TreeEvent::Unchanged,
                }
            }
            TreeOp::Search(search) => {
                if search == self.search {
                    return TreeEvent::Unchanged;
                }
                self.search = search;
                TreeEvent::Changed
            }
            TreeOp::Replace(key, value) => {
                let values = ids(&value).unwrap_or_default();
                match key {
                    KEY_EXPANDED => self.expanded = index.known(values).into_iter().collect(),
                    KEY_SELECTED => self.selected = self.accept_selected(&index, values),
                    _ => self.checked = self.accept_checked(&index, values),
                }
                TreeEvent::Changed
            }
            TreeOp::Value(value) => {
                if let Some(binding) = binding {
                    self.accept_value(&index, &value, binding.mode);
                }
                TreeEvent::Changed
            }
        }
    }

    async fn expand(&mut self, id: &str, viewer: &Viewer) -> TreeEvent {
        let Some(node) = find(&self.nodes, id) else {
            return TreeEvent::Unchanged;
        };
        if !node.is_expandable() {
            return TreeEvent::Unchanged;
        }
        let unloaded = node.children.is_none();
        self.active = Some(id.to_string());
        if unloaded {
            let Some(loader) = self.loader.clone() else {
                return TreeEvent::Unchanged;
            };
            match loader.load(id, viewer).await {
                Ok(children) => {
                    self.set_children(id, children);
                }
                Err(error) => {
                    self.errors
                        .insert(id.to_string(), error.message().to_string());
                    self.expanded.remove(id);
                    return TreeEvent::Changed;
                }
            }
        }
        self.errors.remove(id);
        self.expanded.insert(id.to_string());
        TreeEvent::Changed
    }

    fn collapse(&mut self, id: &str) -> TreeEvent {
        if !self.expanded.remove(id) {
            return TreeEvent::Unchanged;
        }
        self.active = Some(id.to_string());
        TreeEvent::Changed
    }

    /// 多选切换成员；单选的树再点一次已选节点取消选择，TreeSelect 的单选保持选中。
    fn select(&mut self, index: &TreeIndex, id: &str, bound: bool) -> TreeEvent {
        if !self.selectable || !index.contains(id) || index.is_disabled(id) {
            return TreeEvent::Unchanged;
        }
        self.active = Some(id.to_string());
        if self.multiple {
            if !self.selected.remove(id) {
                self.selected.insert(id.to_string());
            }
        } else if !bound && self.selected.len() == 1 && self.selected.contains(id) {
            self.selected.clear();
        } else {
            self.selected = [id.to_string()].into();
        }
        TreeEvent::Changed
    }

    fn check(&mut self, index: &TreeIndex, id: &str) -> TreeEvent {
        if !self.checkable {
            return TreeEvent::Unchanged;
        }
        let Some(next) = toggle_check(index, &self.checked, id, self.check_strictly) else {
            return TreeEvent::Unchanged;
        };
        self.checked = next;
        self.active = Some(id.to_string());
        TreeEvent::Changed
    }
}

fn search_text(value: &Value) -> String {
    let text = match value {
        Value::String(text) => text.as_str(),
        _ => "",
    };
    text.chars().take(MAX_SEARCH_CHARS).collect()
}
