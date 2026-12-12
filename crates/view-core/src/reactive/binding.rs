use super::types::SlotId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MountOp {
    SetText {
        node_id: u32,
        text: String,
    },
    SetAttr {
        node_id: u32,
        name: String,
        value: Option<String>,
        force: bool,
    },
    ReplaceBranch {
        slot_id: u32,
        branch: u32,
        html: String,
    },
}

/// 批量合并后的增量更新队列：同一节点/属性的多次修改合并为最后一次值。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountBatch {
    pub ops: Vec<MountOp>,
}

impl MountBatch {
    pub fn push_coalesced(&mut self, op: MountOp) {
        match &op {
            MountOp::SetText { node_id, .. } => {
                if let Some(existing) =
                    self.ops.iter_mut().rev().find(
                        |o| matches!(o, MountOp::SetText { node_id: id, .. } if id == node_id),
                    )
                {
                    *existing = op;
                    return;
                }
            }
            MountOp::SetAttr { node_id, name, .. } => {
                if let Some(existing) = self.ops.iter_mut().rev().find(|o| {
                    matches!(
                        o,
                        MountOp::SetAttr { node_id: id, name: n, .. } if id == node_id && n == name
                    )
                }) {
                    *existing = op;
                    return;
                }
            }
            MountOp::ReplaceBranch { slot_id, .. } => {
                if let Some(existing) = self.ops.iter_mut().rev().find(
                    |o| matches!(o, MountOp::ReplaceBranch { slot_id: id, .. } if id == slot_id),
                ) {
                    *existing = op;
                    return;
                }
            }
        }
        self.ops.push(op);
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }
}

/// 零装箱轻量绑定目标（用于断线重连无副作用全量快照重建）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingTarget {
    Text { node_id: u32, signal: SlotId },
    Attr { node_id: u32, signal: SlotId },
    Branch { slot_id: u32, owner: SlotId },
}

/// 不含静态字符串拷贝的轻量绑定树。
#[derive(Clone, Debug, Default)]
pub struct BindingTree {
    pub bindings: Vec<BindingTarget>,
}

impl BindingTree {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, target: BindingTarget) {
        self.bindings.push(target);
    }
}

// ============================================================================
// 4. ScopedRuntime（Per-Page 独占，全 Send，零分配 Default 占位）
// ============================================================================
