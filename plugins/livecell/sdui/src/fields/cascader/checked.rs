//! 多选 Cascader 的勾选集合。内部统一展开成「终端节点」集合：末级节点与尚未加载子级的节点，
//! 勾选父级等于勾选它下面全部可用的终端；写回字段值时再按 `ShowCheckedStrategy` 收拢。

use super::tree::{chain, Node, Path};
use std::collections::BTreeSet;

/// 多选时字段值里保存哪一层路径，对齐 Ant Design 的 `SHOW_PARENT` 与 `SHOW_CHILD`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShowCheckedStrategy {
    /// 某个节点下的终端全部勾选时只保存这个节点的路径。
    #[default]
    Parent,
    /// 只保存终端节点的路径。
    Child,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Checked,
    Mixed,
    Unchecked,
}

impl Mark {
    pub fn aria(self) -> &'static str {
        match self {
            Self::Checked => "true",
            Self::Mixed => "mixed",
            Self::Unchecked => "false",
        }
    }
}

pub(super) struct Checked {
    terminals: BTreeSet<Path>,
}

impl Checked {
    /// 树里找不到的路径不进集合：它们不会被渲染成勾选，校验会单独报错。
    pub fn new(roots: &[Node], values: &[Path]) -> Self {
        let mut terminals = BTreeSet::new();
        for path in values {
            if let Some(node) = chain(roots, path).and_then(|nodes| nodes.last().copied()) {
                collect(node, path, false, &mut terminals);
            }
        }
        Self { terminals }
    }

    pub fn mark(&self, node: &Node, path: &Path) -> Mark {
        let mut all = BTreeSet::new();
        collect(node, path, false, &mut all);
        let hit = all
            .iter()
            .filter(|path| self.terminals.contains(*path))
            .count();
        match hit {
            0 => Mark::Unchecked,
            hit if hit == all.len() => Mark::Checked,
            _ => Mark::Mixed,
        }
    }

    /// 切换一个节点后的完整字段值。已全选时取消其下全部终端，否则补齐其下全部可用终端；
    /// 禁用的子树不受父级勾选影响。
    pub fn toggled(
        &self,
        roots: &[Node],
        node: &Node,
        path: &Path,
        strategy: ShowCheckedStrategy,
    ) -> Vec<Path> {
        let mut terminals = self.terminals.clone();
        let mut scope = BTreeSet::new();
        collect(node, path, true, &mut scope);
        if self.mark(node, path) == Mark::Checked {
            terminals.retain(|terminal| !scope.contains(terminal));
        } else {
            terminals.extend(scope);
        }
        serialize(roots, &Self { terminals }, strategy)
    }
}

fn collect(node: &Node, path: &Path, skip_disabled: bool, out: &mut BTreeSet<Path>) {
    if skip_disabled && node.disabled {
        return;
    }
    if node.children.is_empty() {
        out.insert(path.clone());
        return;
    }
    for child in &node.children {
        let mut next = path.clone();
        next.push(child.value.clone());
        collect(child, &next, skip_disabled, out);
    }
}

/// 按树的先序输出，字段值的顺序因此稳定，与点击先后无关。
pub(super) fn serialize(
    roots: &[Node],
    checked: &Checked,
    strategy: ShowCheckedStrategy,
) -> Vec<Path> {
    fn walk(
        nodes: &[Node],
        prefix: &Path,
        checked: &Checked,
        strategy: ShowCheckedStrategy,
        out: &mut Vec<Path>,
    ) {
        for node in nodes {
            let mut path = prefix.clone();
            path.push(node.value.clone());
            match (checked.mark(node, &path), strategy) {
                (Mark::Unchecked, _) => {}
                (Mark::Checked, ShowCheckedStrategy::Parent) => out.push(path),
                _ if node.children.is_empty() => out.push(path),
                _ => walk(&node.children, &path, checked, strategy, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(roots, &Vec::new(), checked, strategy, &mut out);
    out
}
