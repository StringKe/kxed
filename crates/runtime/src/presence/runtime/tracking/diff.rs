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
}
