//! 树节点：服务端给出的数据，不带任何交互状态。

use crate::sdui::PreEscaped;

/// 一个树节点。`children` 为 `None` 表示懒加载节点尚未取回子节点，展开时经 `TreeLoader` 取数；`leaf` 明确声明没有子节点，渲染时不出展开钮。
#[derive(Clone, Debug, PartialEq)]
pub struct TreeNode {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) icon: Option<PreEscaped<String>>,
    pub(crate) disabled: bool,
    pub(crate) leaf: bool,
    pub(crate) children: Option<Vec<TreeNode>>,
}

impl TreeNode {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            disabled: false,
            leaf: false,
            children: Some(Vec::new()),
        }
    }

    /// 图标由服务端给出 `PreEscaped<String>`（或经 `IntoIcon` 转换），树只负责把它放进图标槽位。
    pub fn icon(mut self, icon: impl crate::sdui::IntoIcon) -> Self {
        self.icon = Some(icon.into_icon());
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn leaf(mut self) -> Self {
        self.leaf = true;
        self.children = Some(Vec::new());
        self
    }

    /// 子节点在首次展开时才取：服务端据此调用 `TreeState` 登记的 `TreeLoader`。
    pub fn lazy(mut self) -> Self {
        self.leaf = false;
        self.children = None;
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = TreeNode>) -> Self {
        self.leaf = false;
        self.children = Some(children.into_iter().collect());
        self
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub const fn is_leaf(&self) -> bool {
        self.leaf
    }

    /// 已取回的子节点；懒加载节点尚未展开过时返回 `None`。
    pub fn loaded_children(&self) -> Option<&[TreeNode]> {
        self.children.as_deref()
    }

    /// 是否画展开钮：未加载的懒节点与有子节点的节点都可以展开。
    pub fn is_expandable(&self) -> bool {
        !self.leaf
            && self
                .children
                .as_ref()
                .is_none_or(|children| !children.is_empty())
    }
}

pub(crate) fn find<'a>(nodes: &'a [TreeNode], id: &str) -> Option<&'a TreeNode> {
    for node in nodes {
        if node.id == id {
            return Some(node);
        }
        if let Some(found) = node
            .children
            .as_deref()
            .and_then(|children| find(children, id))
        {
            return Some(found);
        }
    }
    None
}

pub(crate) fn find_mut<'a>(nodes: &'a mut [TreeNode], id: &str) -> Option<&'a mut TreeNode> {
    for node in nodes {
        if node.id == id {
            return Some(node);
        }
        if let Some(found) = node
            .children
            .as_deref_mut()
            .and_then(|children| find_mut(children, id))
        {
            return Some(found);
        }
    }
    None
}

/// 从树中摘下一个节点连同子树并返回。
pub(crate) fn detach(nodes: &mut Vec<TreeNode>, id: &str) -> Option<TreeNode> {
    if let Some(position) = nodes.iter().position(|node| node.id == id) {
        return Some(nodes.remove(position));
    }
    nodes.iter_mut().find_map(|node| {
        node.children
            .as_mut()
            .and_then(|children| detach(children, id))
    })
}

/// 找到 `id` 所在的同级列表与它的位置，拖拽落在 before/after 时用它插入。
pub(crate) fn siblings_of<'a>(
    nodes: &'a mut Vec<TreeNode>,
    id: &str,
) -> Option<(&'a mut Vec<TreeNode>, usize)> {
    if let Some(position) = nodes.iter().position(|node| node.id == id) {
        return Some((nodes, position));
    }
    for node in nodes.iter_mut() {
        if let Some(children) = node.children.as_mut() {
            if let Some(found) = siblings_of(children, id) {
                return Some(found);
            }
        }
    }
    None
}
