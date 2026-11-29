//! 图算法模块（`algo-graph` feature）：带路径压缩与按秩合并的并查集，以及确定性 DAG 拓扑排序与环检测。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// 图算法执行错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GraphError {
    /// 有向图中存在环，返回滞留在环及其下游中的节点名称列表。
    CycleDetected { nodes: Vec<String> },
    /// 边引用了未在节点集合中声明的节点。
    UnknownNode(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CycleDetected { nodes } => {
                write!(
                    formatter,
                    "cycle detected involving nodes: {}",
                    nodes.join(", ")
                )
            }
            Self::UnknownNode(node) => write!(formatter, "edge references unknown node: {node}"),
        }
    }
}

impl std::error::Error for GraphError {}

/// 并查集（Disjoint Set Union），采用路径压缩与按秩合并，均摊近 O(1)。
#[derive(Clone, Debug)]
pub struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<u8>,
    size: Vec<usize>,
    groups: usize,
}

impl UnionFind {
    /// 初始化包含 `0..len` 共 `len` 个独立元素的并查集。
    pub fn new(len: usize) -> Self {
        Self {
            parent: (0..len).collect(),
            rank: vec![0; len],
            size: vec![1; len],
            groups: len,
        }
    }

    /// 元素总数。
    pub fn len(&self) -> usize {
        self.parent.len()
    }

    /// 是否不包含任何元素。
    pub fn is_empty(&self) -> bool {
        self.parent.is_empty()
    }

    /// 当前连通分量（集合）数量。
    pub fn group_count(&self) -> usize {
        self.groups
    }

    /// 查找元素所属集合的代表根（执行迭代路径压缩）；越界返回 `None`。
    pub fn find(&mut self, node: usize) -> Option<usize> {
        if node >= self.parent.len() {
            return None;
        }
        let mut root = node;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut current = node;
        while self.parent[current] != root {
            let next = self.parent[current];
            self.parent[current] = root;
            current = next;
        }
        Some(root)
    }

    /// 合并两个元素所在集合；越界或原本已连通时返回 `false`，实际合并时返回 `true`。
    pub fn join(&mut self, left: usize, right: usize) -> bool {
        let (Some(mut root_left), Some(mut root_right)) = (self.find(left), self.find(right))
        else {
            return false;
        };
        if root_left == root_right {
            return false;
        }
        if self.rank[root_left] < self.rank[root_right] {
            std::mem::swap(&mut root_left, &mut root_right);
        }
        self.parent[root_right] = root_left;
        self.size[root_left] += self.size[root_right];
        if self.rank[root_left] == self.rank[root_right] {
            self.rank[root_left] = self.rank[root_left].saturating_add(1);
        }
        self.groups = self.groups.saturating_sub(1);
        true
    }

    /// 判断两个元素是否属于同一连通分量。
    pub fn is_connected(&mut self, left: usize, right: usize) -> bool {
        match (self.find(left), self.find(right)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    /// 查询元素所在集合的成员数量；越界返回 `0`。
    pub fn group_size(&mut self, node: usize) -> usize {
        match self.find(node) {
            Some(root) => self.size[root],
            None => 0,
        }
    }

    /// 导出全部连通分量的有序成员列表（按各组最小元素升序排列）。
    pub fn groups(&mut self) -> Vec<Vec<usize>> {
        let mut grouped: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for node in 0..self.parent.len() {
            if let Some(root) = self.find(node) {
                grouped.entry(root).or_default().push(node);
            }
        }
        let mut result: Vec<Vec<usize>> = grouped.into_values().collect();
        result.sort_by_key(|members| members.first().copied().unwrap_or(usize::MAX));
        result
    }
}

/// 确定性 Kahn 拓扑排序：每条边 `(from, to)` 表示 `from` 必须排在 `to` 之前，同层按字典序稳定输出。
pub fn topological_sort<T>(nodes: &[T], edges: &[(T, T)]) -> Result<Vec<T>, GraphError>
where
    T: Ord + Clone + fmt::Display,
{
    let mut in_degree: BTreeMap<T, usize> = BTreeMap::new();
    let mut adjacency: BTreeMap<T, BTreeSet<T>> = BTreeMap::new();
    for node in nodes {
        in_degree.entry(node.clone()).or_insert(0);
        adjacency.entry(node.clone()).or_default();
    }
    for (from, to) in edges {
        if !in_degree.contains_key(from) {
            return Err(GraphError::UnknownNode(from.to_string()));
        }
        if !in_degree.contains_key(to) {
            return Err(GraphError::UnknownNode(to.to_string()));
        }
        if from == to {
            return Err(GraphError::CycleDetected {
                nodes: vec![from.to_string()],
            });
        }
        if adjacency
            .entry(from.clone())
            .or_default()
            .insert(to.clone())
        {
            if let Some(deg) = in_degree.get_mut(to) {
                *deg += 1;
            }
        }
    }
    let mut ready: BTreeSet<T> = in_degree
        .iter()
        .filter(|(_, &deg)| deg == 0)
        .map(|(node, _)| node.clone())
        .collect();
    let mut ordered = Vec::with_capacity(in_degree.len());
    while let Some(node) = ready.pop_first() {
        ordered.push(node.clone());
        if let Some(neighbors) = adjacency.get(&node) {
            for next in neighbors {
                if let Some(deg) = in_degree.get_mut(next) {
                    *deg -= 1;
                    if *deg == 0 {
                        ready.insert(next.clone());
                    }
                }
            }
        }
    }
    if ordered.len() != in_degree.len() {
        let remaining = in_degree
            .into_iter()
            .filter(|(_, deg)| *deg > 0)
            .map(|(node, _)| node.to_string())
            .collect();
        return Err(GraphError::CycleDetected { nodes: remaining });
    }
    Ok(ordered)
}

/// 判断给定有向图是否包含环（未声明节点或自环均视为非法/存在环时返回 `true`）。
pub fn has_cycle<T>(nodes: &[T], edges: &[(T, T)]) -> bool
where
    T: Ord + Clone + fmt::Display,
{
    matches!(
        topological_sort(nodes, edges),
        Err(GraphError::CycleDetected { .. })
    )
}
