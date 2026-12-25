use crate::fabric::{MAX_NODES, NodeId};

/// 保存最多 32 个 Task 执行节点负载，数据全部内联存储。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskLoadSnapshot {
    entries: [(NodeId, u32); MAX_NODES],
    len: usize,
}

impl TaskLoadSnapshot {
    pub(crate) const fn new() -> Self {
        Self {
            entries: [(NodeId(0), 0); MAX_NODES],
            len: 0,
        }
    }

    /// 按 `NodeId` 升序返回有效负载项。
    pub fn as_slice(&self) -> &[(NodeId, u32)] {
        &self.entries[..self.len]
    }

    /// 迭代当前快照的有效负载项。
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &(NodeId, u32)> {
        self.as_slice().iter()
    }

    /// 返回快照中的负载项数。
    pub const fn len(&self) -> usize {
        self.len
    }

    /// 返回快照是否没有可用节点。
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn insert(&mut self, entry: (NodeId, u32)) {
        let index = self
            .as_slice()
            .partition_point(|current| current.0 < entry.0);
        if index < self.len && self.entries[index].0 == entry.0 {
            self.entries[index] = entry;
            return;
        }
        if index >= MAX_NODES {
            return;
        }
        let end = self.len.min(MAX_NODES - 1);
        self.entries.copy_within(index..end, index + 1);
        self.entries[index] = entry;
        self.len = (self.len + 1).min(MAX_NODES);
    }
}

impl Default for TaskLoadSnapshot {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> IntoIterator for &'a TaskLoadSnapshot {
    type Item = &'a (NodeId, u32);
    type IntoIter = std::slice::Iter<'a, (NodeId, u32)>;

    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_fixed_capacity_sorted_and_deduplicated() {
        let mut snapshot = TaskLoadSnapshot::new();
        for node in (1..=(MAX_NODES as u128 + 1)).rev() {
            snapshot.insert((NodeId(node), node as u32));
        }
        snapshot.insert((NodeId(2), 99));

        assert_eq!(snapshot.len(), MAX_NODES);
        assert_eq!(snapshot.as_slice()[0], (NodeId(1), 1));
        assert_eq!(snapshot.as_slice()[1], (NodeId(2), 99));
        assert_eq!(
            snapshot.as_slice()[MAX_NODES - 1].0,
            NodeId(MAX_NODES as u128)
        );
        assert!(
            snapshot
                .as_slice()
                .windows(2)
                .all(|nodes| nodes[0].0 < nodes[1].0)
        );
    }

    #[test]
    fn snapshot_has_no_heap_backing_storage() {
        let raw = std::mem::size_of::<[(NodeId, u32); MAX_NODES]>() + std::mem::size_of::<usize>();
        let alignment = std::mem::align_of::<TaskLoadSnapshot>();
        assert_eq!(
            std::mem::size_of::<TaskLoadSnapshot>(),
            raw.div_ceil(alignment) * alignment
        );
    }
}
