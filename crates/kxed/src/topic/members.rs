use crate::runtime::Runtime;
use kxed_fabric::Uid;
use std::collections::HashSet;

/// uid 在查询时按连接表现取：连接加入 topic 后才 bind 或换绑 uid 时，成员随之变化；没有绑定 uid 的连接不计。
impl kxed_presence::TopicMemberSource for Runtime {
    fn local_topic_members(&self, topic: &str, limit: usize) -> Vec<Uid> {
        let snapshot = self.topics.snapshot(topic);
        // 先在锁内只取 Weak：最后一个强引用在锁内释放会让 ConnInner::drop 重入同一把锁。
        let members: Vec<_> = {
            let connections = self.connections.lock();
            snapshot
                .connections()
                .keys()
                .filter_map(|id| connections.get(id).cloned())
                .collect()
        };
        let mut seen = HashSet::new();
        members
            .into_iter()
            .filter_map(|connection| connection.upgrade()?.uid())
            .filter(|uid| seen.insert(uid.clone()))
            .take(limit)
            .collect()
    }
}
