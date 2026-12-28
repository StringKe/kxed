//! 进程内有序集合的顺序统计 B+ 树：按 `(Reverse(score), member)` 维护子树计数，支持 O(log N) 写与名次查询。

use std::cmp::{Ordering, Reverse};
use std::sync::Arc;

const MAX_LEAF: usize = 32;
const MAX_BRANCH: usize = 16;

pub(super) type OrderEntry = (Reverse<i64>, Arc<str>);

#[derive(Default)]
pub(super) struct OrderTree {
    root: Option<OrderNode>,
}

struct OrderNode {
    max: OrderEntry,
    size: usize,
    kind: NodeKind,
}

enum NodeKind {
    Leaf(Vec<OrderEntry>),
    Branch(Vec<OrderNode>),
}

fn cmp_entry(entry: &OrderEntry, score: i64, member: &str) -> Ordering {
    entry
        .0
        .cmp(&Reverse(score))
        .then_with(|| entry.1.as_ref().cmp(member))
}

impl OrderTree {
    pub(super) fn insert(&mut self, entry: OrderEntry) {
        match self.root.as_mut() {
            None => self.root = Some(OrderNode::leaf(vec![entry])),
            Some(root) => {
                if let Some(right) = root.insert(entry) {
                    let left = self.root.take().expect("root present");
                    self.root = Some(OrderNode::branch(vec![left, right]));
                }
            }
        }
    }

    pub(super) fn remove(&mut self, score: i64, member: &str) -> Option<OrderEntry> {
        let root = self.root.as_mut()?;
        let removed = root.remove(score, member)?;
        if root.size == 0 {
            self.root = None;
            return Some(removed);
        }
        while let Some(OrderNode {
            kind: NodeKind::Branch(children),
            ..
        }) = self.root.as_mut()
            && children.len() == 1
        {
            self.root = children.pop();
        }
        Some(removed)
    }

    pub(super) fn rank(&self, score: i64, member: &str) -> Option<usize> {
        let mut node = self.root.as_ref()?;
        let mut offset = 0;
        loop {
            match &node.kind {
                NodeKind::Leaf(items) => {
                    return items
                        .binary_search_by(|e| cmp_entry(e, score, member))
                        .ok()
                        .map(|idx| offset + idx);
                }
                NodeKind::Branch(children) => {
                    let idx = children
                        .partition_point(|c| cmp_entry(&c.max, score, member) == Ordering::Less);
                    if idx == children.len() {
                        return None;
                    }
                    offset += children[..idx].iter().map(|c| c.size).sum::<usize>();
                    node = &children[idx];
                }
            }
        }
    }

    pub(super) fn top(&self, limit: usize) -> Vec<(String, i64)> {
        self.range(0, limit)
    }

    pub(super) fn range(&self, offset: usize, limit: usize) -> Vec<(String, i64)> {
        if limit == 0 {
            return Vec::new();
        }
        let Some(root) = self.root.as_ref() else {
            return Vec::new();
        };
        if offset >= root.size {
            return Vec::new();
        }
        let take = limit.min(root.size - offset);
        let mut out = Vec::with_capacity(take);
        let mut skip = offset;
        root.collect_range(&mut skip, take, &mut out);
        out
    }
}

impl OrderNode {
    fn leaf(items: Vec<OrderEntry>) -> Self {
        let max = items.last().expect("non-empty leaf").clone();
        let size = items.len();
        Self {
            max,
            size,
            kind: NodeKind::Leaf(items),
        }
    }

    fn branch(children: Vec<OrderNode>) -> Self {
        let max = children.last().expect("non-empty branch").max.clone();
        let size = children.iter().map(|c| c.size).sum();
        Self {
            max,
            size,
            kind: NodeKind::Branch(children),
        }
    }

    fn child_len(&self) -> usize {
        match &self.kind {
            NodeKind::Leaf(items) => items.len(),
            NodeKind::Branch(children) => children.len(),
        }
    }

    fn insert(&mut self, entry: OrderEntry) -> Option<OrderNode> {
        self.size += 1;
        if entry > self.max {
            self.max = entry.clone();
        }
        match &mut self.kind {
            NodeKind::Leaf(items) => {
                let idx = items.partition_point(|item| item < &entry);
                items.insert(idx, entry);
                if items.len() > MAX_LEAF {
                    let right = items.split_off(items.len() / 2);
                    self.max = items.last().expect("non-empty leaf").clone();
                    self.size = items.len();
                    return Some(Self::leaf(right));
                }
                None
            }
            NodeKind::Branch(children) => {
                let idx = children
                    .partition_point(|child| child.max < entry)
                    .min(children.len() - 1);
                if let Some(split) = children[idx].insert(entry) {
                    children.insert(idx + 1, split);
                    if children.len() > MAX_BRANCH {
                        let right = children.split_off(children.len() / 2);
                        self.max = children.last().expect("non-empty branch").max.clone();
                        self.size = children.iter().map(|c| c.size).sum();
                        return Some(Self::branch(right));
                    }
                }
                None
            }
        }
    }

    fn remove(&mut self, score: i64, member: &str) -> Option<OrderEntry> {
        match &mut self.kind {
            NodeKind::Leaf(items) => {
                let idx = items
                    .binary_search_by(|e| cmp_entry(e, score, member))
                    .ok()?;
                let removed = items.remove(idx);
                self.size -= 1;
                if idx == items.len()
                    && let Some(last) = items.last()
                {
                    self.max = last.clone();
                }
                Some(removed)
            }
            NodeKind::Branch(children) => {
                let idx = children
                    .partition_point(|c| cmp_entry(&c.max, score, member) == Ordering::Less);
                if idx == children.len() {
                    return None;
                }
                let was_last = idx + 1 == children.len();
                let removed = children[idx].remove(score, member)?;
                self.size -= 1;
                if children[idx].size == 0 {
                    children.remove(idx);
                } else {
                    try_merge(children, idx);
                }
                if was_last && let Some(last) = children.last() {
                    self.max = last.max.clone();
                }
                Some(removed)
            }
        }
    }

    fn collect_range(&self, skip: &mut usize, limit: usize, out: &mut Vec<(String, i64)>) {
        if out.len() >= limit {
            return;
        }
        if *skip >= self.size {
            *skip -= self.size;
            return;
        }
        match &self.kind {
            NodeKind::Leaf(items) => {
                let start = *skip;
                *skip = 0;
                let end = (start + (limit - out.len())).min(items.len());
                for (Reverse(score), member) in &items[start..end] {
                    out.push((member.to_string(), *score));
                }
            }
            NodeKind::Branch(children) => {
                for child in children {
                    if out.len() >= limit {
                        break;
                    }
                    if *skip >= child.size {
                        *skip -= child.size;
                        continue;
                    }
                    child.collect_range(skip, limit, out);
                }
            }
        }
    }
}

fn merge_into(left: &mut OrderNode, right: OrderNode) {
    left.max = right.max;
    left.size += right.size;
    match (&mut left.kind, right.kind) {
        (NodeKind::Leaf(a), NodeKind::Leaf(mut b)) => a.append(&mut b),
        (NodeKind::Branch(a), NodeKind::Branch(mut b)) => a.append(&mut b),
        _ => unreachable!("sibling nodes share height"),
    }
}

fn try_merge(children: &mut Vec<OrderNode>, idx: usize) {
    let (len, max) = match &children[idx].kind {
        NodeKind::Leaf(items) => (items.len(), MAX_LEAF),
        NodeKind::Branch(nodes) => (nodes.len(), MAX_BRANCH),
    };
    if len * 4 >= max {
        return;
    }
    if idx > 0 && children[idx - 1].child_len() + len <= max {
        let right = children.remove(idx);
        merge_into(&mut children[idx - 1], right);
    } else if idx + 1 < children.len() && len + children[idx + 1].child_len() <= max {
        let right = children.remove(idx + 1);
        merge_into(&mut children[idx], right);
    }
}
