//! 树的服务端状态：节点、展开、选择、勾选、搜索词与懒加载错误。每次事件应用后把集合写回
//! `$tree.<名>.*`，重挂后的新实例从 store 读回同一份状态。

mod events;
mod moves;
mod sync;

pub use events::TreeEvent;
pub use moves::{DropPosition, TreeMove};
pub(crate) use sync::{ids as value_ids, TreeView, ValueBinding, ValueMode};

use super::check::{conduct_index, TreeCheckState};
use super::index::TreeIndex;
use super::loader::{ErasedTreeLoader, TreeLoader};
use super::node::TreeNode;
use super::TREE_FIELD_ROOT;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) const KEY_EXPANDED: &str = "expanded";
pub(crate) const KEY_SELECTED: &str = "selected";
pub(crate) const KEY_CHECKED: &str = "checked";
pub(crate) const KEY_SEARCH: &str = "search";

/// 一棵树的完整状态。树名必须是 field path 安全的标识符（字母、数字、`_` 与 `-`），
/// 它同时是 store 命名空间与 wire 动作前缀。`Tree` 渲染前克隆一份状态，loader 是 `Arc`。
#[derive(Clone)]
pub struct TreeState {
    name: String,
    nodes: Vec<TreeNode>,
    loader: Option<Arc<dyn ErasedTreeLoader>>,
    multiple: bool,
    selectable: bool,
    checkable: bool,
    check_strictly: bool,
    draggable: bool,
    expanded: BTreeSet<String>,
    selected: BTreeSet<String>,
    checked: BTreeSet<String>,
    search: String,
    active: Option<String>,
    errors: BTreeMap<String, String>,
    adopted: bool,
}

impl TreeState {
    pub fn new(name: impl Into<String>, nodes: impl IntoIterator<Item = TreeNode>) -> Self {
        Self {
            name: name.into(),
            nodes: dedupe(nodes.into_iter().collect(), &mut BTreeSet::new()),
            loader: None,
            multiple: false,
            selectable: true,
            checkable: false,
            check_strictly: false,
            draggable: false,
            expanded: BTreeSet::new(),
            selected: BTreeSet::new(),
            checked: BTreeSet::new(),
            search: String::new(),
            active: None,
            errors: BTreeMap::new(),
            adopted: false,
        }
    }

    pub fn loader(mut self, loader: impl TreeLoader) -> Self {
        self.loader = Some(Arc::new(loader));
        self
    }

    pub fn multiple(mut self) -> Self {
        self.multiple = true;
        self
    }

    /// 关掉选择后点击文案不产生任何状态变化，勾选仍可用。
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    pub fn checkable(mut self) -> Self {
        self.checkable = true;
        self
    }

    /// 父子勾选互不关联，也不出现半选。隐含 `checkable`。
    pub fn check_strictly(mut self) -> Self {
        self.checkable = true;
        self.check_strictly = true;
        self
    }

    /// 允许拖拽。落点只产生 `TreeEvent::Move` 提议，是否接受由应用决定。
    pub fn draggable(mut self) -> Self {
        self.draggable = true;
        self
    }

    /// 展开当前已取回的全部有子节点的节点，懒节点不会因此触发取数。
    pub fn default_expand_all(mut self) -> Self {
        let index = TreeIndex::new(&self.nodes);
        let parents = index
            .order()
            .iter()
            .filter(|id| !index.children(id).is_empty());
        self.expanded.extend(parents.cloned());
        self
    }

    pub fn default_expanded(mut self, ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.expanded.extend(ids.into_iter().map(Into::into));
        self
    }

    pub fn default_selected(mut self, ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.selected.extend(ids.into_iter().map(Into::into));
        self
    }

    pub fn default_checked(mut self, ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.checked.extend(ids.into_iter().map(Into::into));
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn nodes(&self) -> &[TreeNode] {
        &self.nodes
    }

    /// 整体替换节点，例如 mount 里取回了新的根。已有的展开、选择与勾选按新节点过滤后保留。
    pub fn set_nodes(&mut self, nodes: impl IntoIterator<Item = TreeNode>) {
        self.nodes = dedupe(nodes.into_iter().collect(), &mut BTreeSet::new());
        self.errors.clear();
    }

    /// 给一个节点装上子节点，应用在 mount 里预取某条路径时用它。树里已有的 id 被丢弃；节点不存在时返回 false。
    pub fn set_children(&mut self, id: &str, children: impl IntoIterator<Item = TreeNode>) -> bool {
        let index = TreeIndex::new(&self.nodes);
        let replaced: BTreeSet<String> = index.descendants(id, false).into_iter().collect();
        let mut seen: BTreeSet<String> = index
            .order()
            .iter()
            .filter(|known| !replaced.contains(*known))
            .cloned()
            .collect();
        let children = dedupe(children.into_iter().collect(), &mut seen);
        let Some(node) = super::node::find_mut(&mut self.nodes, id) else {
            return false;
        };
        node.leaf = false;
        node.children = Some(children);
        self.errors.remove(id);
        if self.checkable && !self.check_strictly {
            self.checked = self.check_state(&TreeIndex::new(&self.nodes)).checked;
        }
        true
    }

    pub const fn is_multiple(&self) -> bool {
        self.multiple
    }

    pub const fn is_selectable(&self) -> bool {
        self.selectable
    }

    pub const fn is_checkable(&self) -> bool {
        self.checkable
    }

    pub const fn is_check_strictly(&self) -> bool {
        self.check_strictly
    }

    pub const fn is_draggable(&self) -> bool {
        self.draggable
    }

    pub fn expanded(&self) -> Vec<String> {
        TreeIndex::new(&self.nodes).known(self.expanded.iter().cloned())
    }

    pub fn selected(&self) -> Vec<String> {
        TreeIndex::new(&self.nodes).known(self.selected.iter().cloned())
    }

    /// 联动之后的勾选与半选；严格模式下没有半选。
    pub fn checked(&self) -> TreeCheckState {
        self.check_state(&TreeIndex::new(&self.nodes))
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    /// 懒加载失败时给该节点记下的文案，下一次成功展开时清掉。
    pub fn error(&self, id: &str) -> Option<&str> {
        self.errors.get(id).map(String::as_str)
    }

    /// 本树在 field store 里的命名空间，例如 `$tree.files`；纯数字树名写成 `$tree._7`。
    pub fn field_root(&self) -> String {
        if self.name.parse::<usize>().is_ok() {
            format!("{TREE_FIELD_ROOT}._{}", self.name)
        } else {
            format!("{TREE_FIELD_ROOT}.{}", self.name)
        }
    }

    pub fn field_path(&self, key: &str) -> String {
        format!("{}.{key}", self.field_root())
    }

    pub fn field_target(&self, key: &str) -> String {
        format!("field:{}", self.field_path(key))
    }

    /// 结构化动作的 wire 目标，例如 `$tree.files.$toggle`。它不是 `$field.*`，runtime 原样交给组件。
    pub fn action(&self, operation: &str) -> String {
        format!("{}.${operation}", self.field_root())
    }

    pub(crate) fn check_state(&self, index: &TreeIndex) -> TreeCheckState {
        if self.check_strictly {
            let checked = index
                .known(self.checked.iter().cloned())
                .into_iter()
                .collect();
            return TreeCheckState {
                checked,
                half: BTreeSet::new(),
            };
        }
        conduct_index(index, self.checked.iter().cloned())
    }

    pub(crate) fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }
}

/// 同一个 id 只留第一次出现的节点。重复 id 会让事件与渲染指向两个节点，这里在入口处挡掉。
fn dedupe(nodes: Vec<TreeNode>, seen: &mut BTreeSet<String>) -> Vec<TreeNode> {
    let mut kept = Vec::with_capacity(nodes.len());
    for mut node in nodes {
        if !seen.insert(node.id.clone()) {
            continue;
        }
        node.children = node.children.map(|children| dedupe(children, seen));
        kept.push(node);
    }
    kept
}
