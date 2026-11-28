use crate::runtime::Runtime;
use kxed_runtime::fabric::Uid;
use std::collections::HashSet;

/// 每次持连接表锁至少取的候选数：匿名连接或同一 uid 的多条连接不增加成员，按「还差几个」取会在尾部退化为每条连接加一次锁。
const MIN_BATCH: usize = 64;

/// uid 在查询时按连接表现取：连接加入 topic 后才 bind 或换绑 uid 时，成员随之变化；没有绑定 uid 的连接不计。
impl kxed_runtime::presence::TopicMemberSource for Runtime {
    fn topic_members_local(&self, topic: &str, limit: usize) -> Vec<Uid> {
        let snapshot = self.topics.snapshot(topic);
        let mut ids = snapshot.connections().keys();
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        // 连接表锁与连接建立、关闭共用：分批取候选，攒够 limit 个 uid 就停，大 topic 不在锁内整表扫描。
        while members.len() < limit {
            let wanted = (limit - members.len()).max(MIN_BATCH);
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
        members.truncate(limit);
        members
    }
}
