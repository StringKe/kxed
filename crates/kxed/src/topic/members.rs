use crate::runtime::Runtime;
use kxed_fabric::Uid;
use std::collections::HashSet;

/// uid 在查询时按连接表现取：连接加入 topic 后才 bind 或换绑 uid 时，成员随之变化；没有绑定 uid 的连接不计。
impl kxed_presence::TopicMemberSource for Runtime {
    fn local_topic_members(&self, topic: &str, limit: usize) -> Vec<Uid> {
        let snapshot = self.topics.snapshot(topic);
        let mut ids = snapshot.connections().keys();
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        // 连接表锁与连接建立、关闭共用：每批只取还差的个数，攒够 limit 个 uid 就停，大 topic 不在锁内整表扫描。
        while members.len() < limit {
            let wanted = limit - members.len();
            // 锁内只取 Weak：最后一个强引用在锁内释放会让 ConnInner::drop 重入同一把锁。
            let batch: Vec<_> = {
                let connections = self.connections.lock();
                ids.by_ref()
                    .filter_map(|id| connections.get(id).cloned())
                    .take(wanted)
                    .collect()
            };
            if batch.is_empty() {
                break;
            }
            members.extend(
                batch
                    .into_iter()
                    .filter_map(|connection| connection.upgrade()?.uid())
                    .filter(|uid| seen.insert(uid.clone())),
            );
        }
        members
    }
}
