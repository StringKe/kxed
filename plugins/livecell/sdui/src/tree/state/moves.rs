//! 拖拽移动。浏览器只报告「把谁放到谁的哪一侧」，`TreeState` 在应用时复核后交给应用决定；
//! 应用经 service 持久化成功后再调用 `apply_move` 改内存里的树。

use super::TreeState;
use crate::tree::index::TreeIndex;
use crate::tree::node::{detach, find, find_mut, siblings_of};

/// 落点相对目标节点的位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropPosition {
    Before,
    After,
    Inside,
}

impl DropPosition {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "before" => Some(Self::Before),
            "after" => Some(Self::After),
            "inside" => Some(Self::Inside),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
            Self::Inside => "inside",
        }
    }
}

/// 一次已复核的移动提议：两个节点都存在、被拖节点可用、目标不在被拖节点的子树里。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeMove {
    pub id: String,
    pub target: String,
    pub position: DropPosition,
}

impl TreeState {
    /// 按当前树复核一次移动。拖拽未开启、节点不存在、把节点放进自己的子树、
    /// 放进声明为叶子或尚未取回子节点的节点，都返回 `None`。
    pub fn validate_move(
        &self,
        id: &str,
        target: &str,
        position: DropPosition,
    ) -> Option<TreeMove> {
        let index = TreeIndex::new(&self.nodes);
        if !self.draggable || id == target || !index.contains(id) || !index.contains(target) {
            return None;
        }
        if index.is_disabled(id) || index.is_descendant(target, id) {
            return None;
        }
        if position == DropPosition::Inside {
            let node = find(&self.nodes, target)?;
            if node.leaf || node.children.is_none() {
                return None;
            }
        }
        Some(TreeMove {
            id: id.to_string(),
            target: target.to_string(),
            position,
        })
    }

    /// 执行一次移动。执行前按当前树再复核一次，树在提议之后变过时返回 false 且不改动。
    pub fn apply_move(&mut self, proposal: &TreeMove) -> bool {
        if self
            .validate_move(&proposal.id, &proposal.target, proposal.position)
            .is_none()
        {
            return false;
        }
        let Some(node) = detach(&mut self.nodes, &proposal.id) else {
            return false;
        };
        match proposal.position {
            DropPosition::Inside => {
                let Some(target) = find_mut(&mut self.nodes, &proposal.target) else {
                    return false;
                };
                target.children.get_or_insert_with(Vec::new).push(node);
                self.expanded.insert(proposal.target.clone());
            }
            DropPosition::Before | DropPosition::After => {
                let Some((siblings, position)) = siblings_of(&mut self.nodes, &proposal.target)
                else {
                    return false;
                };
                let offset = usize::from(proposal.position == DropPosition::After);
                siblings.insert(position + offset, node);
            }
        }
        self.active = Some(proposal.id.clone());
        if self.checkable && !self.check_strictly {
            self.checked = self.check_state(&TreeIndex::new(&self.nodes)).checked;
        }
        true
    }
}
