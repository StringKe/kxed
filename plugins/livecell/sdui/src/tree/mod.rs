//! 通用树组件。节点数据由服务端给出，展开、选择、勾选与搜索都是服务端 `TreeState` 的状态；
//! 浏览器只负责键盘焦点移动与拖拽手势，意图经 livecell call 回到服务端，在应用时对当前状态求值。

mod check;
mod index;
mod loader;
mod node;
mod render;
mod search;
mod state;
#[cfg(test)]
mod tests;

pub use check::{conduct, ShowChecked, TreeCheckState};
pub use loader::{tree_loader, TreeError, TreeFuture, TreeLoader};
pub use node::TreeNode;
pub use render::Tree;
pub use state::{DropPosition, TreeEvent, TreeMove, TreeState};

pub(crate) use check::{conduct_index, strategy_values, toggle_check};
pub(crate) use index::TreeIndex;
pub(crate) use render::{render_tree, search_input, TreeMarkup};
pub(crate) use state::{value_ids, TreeView, ValueBinding, ValueMode};

use crate::{ElementKind, Style};

/// 树状态在 field store 里的顶层命名空间，与 `$table` 同理独占一个顶层键。
pub const TREE_FIELD_ROOT: &str = "$tree";

/// 树组件与 TreeSelect 共用的样式表，随 HTML 一起收集。
pub(crate) fn tree_style() -> Style {
    crate::style!(file: "assets/tree.css")
}

/// 树的主题槽位：容器、行、展开钮、勾选框、图标、文案、命中高亮与状态提示。
impl ElementKind {
    pub const TREE: Self = Self::new("kxed-tree");
    pub const TREE_LIST: Self = Self::new("kxed-tree-list");
    pub const TREE_GROUP: Self = Self::new("kxed-tree-group");
    pub const TREE_ITEM: Self = Self::new("kxed-tree-item");
    pub const TREE_ROW: Self = Self::new("kxed-tree-row");
    pub const TREE_TOGGLE: Self = Self::new("kxed-tree-toggle");
    pub const TREE_CHECKBOX: Self = Self::new("kxed-tree-checkbox");
    pub const TREE_ICON: Self = Self::new("kxed-tree-icon");
    pub const TREE_LABEL: Self = Self::new("kxed-tree-label");
    pub const TREE_MARK: Self = Self::new("kxed-tree-mark");
    pub const TREE_STATUS: Self = Self::new("kxed-tree-status");
    pub const TREE_ERROR: Self = Self::new("kxed-tree-error");
    pub const TREE_SEARCH: Self = Self::new("kxed-tree-search");
    pub const TREE_SHOW_LINE: Self = Self::new("kxed-tree-show-line");
}

/// TreeSelect 的槽位：触发器、已选标签与下拉面板。
impl ElementKind {
    pub const TREE_SELECT: Self = Self::new("kxed-tree-select");
    pub const TREE_SELECT_TRIGGER: Self = Self::new("kxed-tree-select-trigger");
    pub const TREE_SELECT_TAG: Self = Self::new("kxed-tree-select-tag");
    pub const TREE_SELECT_REMOVE: Self = Self::new("kxed-tree-select-remove");
    pub const TREE_SELECT_PLACEHOLDER: Self = Self::new("kxed-tree-select-placeholder");
    pub const TREE_SELECT_PANEL: Self = Self::new("kxed-tree-select-panel");
}
