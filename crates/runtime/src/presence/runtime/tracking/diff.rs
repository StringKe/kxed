//! 把按发生顺序记下的 uid 级变化合成每个 topic 一个 diff：进程离开时几千条离开只产生一次宿主回调。

use super::table::Changes;
use crate::fabric::Uid;
use crate::presence::tracking::{PresenceChange, PresenceDiff, PresenceMember};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
struct Batch {
    joins: Vec<Option<PresenceMember>>,
    joined_at: HashMap<Uid, usize>,
    leaves: Vec<PresenceMember>,
}

/// 批内先加入后离开的 uid 相互抵消，先离开后加入的两边各留一项；topic 按第一次出现的顺序排列。
pub(super) fn merge(changes: Changes) -> Vec<PresenceDiff> {
    let mut order: Vec<Arc<str>> = Vec::new();
    let mut batches: HashMap<Arc<str>, Batch> = HashMap::new();
    for (topic, change) in changes {
        let batch = batches.entry(topic.clone()).or_insert_with(|| {
            order.push(topic.clone());
            Batch::default()
        });
        match change {
            PresenceChange::Joined(member) => {
                batch
                    .joined_at
                    .insert(member.uid.clone(), batch.joins.len());
                batch.joins.push(Some(member));
            }
            PresenceChange::Left(member) => match batch.joined_at.remove(&member.uid) {
                Some(index) => batch.joins[index] = None,
                None => batch.leaves.push(member),
            },
        }
    }
    order
        .into_iter()
        .filter_map(|topic| {
            let batch = batches.remove(&topic)?;
            let joins: Vec<PresenceMember> = batch.joins.into_iter().flatten().collect();
            (!joins.is_empty() || !batch.leaves.is_empty())
                .then(|| PresenceDiff::new(topic, joins, batch.leaves))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    fn member(uid: &str, meta: &'static str) -> PresenceMember {
        PresenceMember::new(Uid::from(uid), Bytes::from_static(meta.as_bytes()))
    }

    fn change(topic: &str, change: PresenceChange) -> (Arc<str>, PresenceChange) {
        (Arc::from(topic), change)
    }

    #[test]
    fn changes_merge_into_one_diff_per_topic_in_first_seen_order() {
        let changes = vec![
            change("b", PresenceChange::Left(member("bob", "1"))),
            change("a", PresenceChange::Joined(member("alice", "2"))),
            change("b", PresenceChange::Left(member("carol", "3"))),
            change("b", PresenceChange::Joined(member("dave", "4"))),
        ];
        assert_eq!(
            merge(changes),
            vec![
                PresenceDiff::new(
                    "b",
                    vec![member("dave", "4")],
                    vec![member("bob", "1"), member("carol", "3")]
                ),
                PresenceDiff::new("a", vec![member("alice", "2")], Vec::new()),
            ]
        );
    }

    #[test]
    fn a_join_then_leave_cancels_and_a_leave_then_join_keeps_both_sides() {
        let changes = vec![
            change("room", PresenceChange::Joined(member("alice", "1"))),
            change("room", PresenceChange::Left(member("alice", "1"))),
            change("room", PresenceChange::Left(member("bob", "old"))),
            change("room", PresenceChange::Joined(member("bob", "new"))),
        ];
        assert_eq!(
            merge(changes),
            vec![PresenceDiff::new(
                "room",
                vec![member("bob", "new")],
                vec![member("bob", "old")]
            )]
        );
        let cancelled = vec![
            change("room", PresenceChange::Joined(member("alice", "1"))),
            change("room", PresenceChange::Left(member("alice", "1"))),
        ];
        assert!(merge(cancelled).is_empty(), "no frame for a net no-op");
    }

    /// INV-05a 反例：若输入违反 Table 严格交替前提（连续两次 Joined 后 Left），旧 Joined 会残留泄漏。
    #[test]
    fn counterexample_consecutive_joins_leak_stale_join_after_leave() {
        let changes = vec![
            change("room", PresenceChange::Joined(member("alice", "v1"))),
            change("room", PresenceChange::Joined(member("alice", "v2"))),
            change("room", PresenceChange::Left(member("alice", "v2"))),
        ];
        let diffs = merge(changes);
        assert_eq!(
            diffs,
            vec![PresenceDiff::new(
                "room",
                vec![member("alice", "v1")],
                Vec::new()
            )]
        );
    }

    /// INV-13 穷举有界检验：在严格交替前提下，长度 1..=8 的全部交替序列都坍缩到精确的最小净迁移。
    #[test]
    fn bounded_model_check_all_alternating_sequences_up_to_len_8() {
        for start_join in [true, false] {
            for len in 1..=8usize {
                let mut changes = Vec::with_capacity(len);
                for step in 0..len {
                    let is_join = (step % 2 == 0) == start_join;
                    let tag: &'static str = match step {
                        0 => "0",
                        1 => "1",
                        2 => "2",
                        3 => "3",
                        4 => "4",
                        5 => "5",
                        6 => "6",
                        _ => "7",
                    };
                    let ev = if is_join {
                        PresenceChange::Joined(member("u", tag))
                    } else {
                        PresenceChange::Left(member("u", tag))
                    };
                    changes.push(change("t", ev));
                }
                let diffs = merge(changes);
                let end_join = ((len - 1) % 2 == 0) == start_join;
                match (start_join, end_join) {
                    (true, false) => assert!(diffs.is_empty()),
                    (true, true) => {
                        assert_eq!(diffs.len(), 1);
                        assert_eq!(diffs[0].joins.len(), 1);
                        assert!(diffs[0].leaves.is_empty());
                    }
                    (false, false) => {
                        assert_eq!(diffs.len(), 1);
                        assert!(diffs[0].joins.is_empty());
                        assert_eq!(diffs[0].leaves.len(), 1);
                    }
                    (false, true) => {
                        assert_eq!(diffs.len(), 1);
                        assert_eq!(diffs[0].joins.len(), 1);
                        assert_eq!(diffs[0].leaves.len(), 1);
                    }
                }
            }
        }
    }
}
