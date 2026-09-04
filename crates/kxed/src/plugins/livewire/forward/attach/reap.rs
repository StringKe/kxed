//! attachment 的周期回收与全量回收：peer 离开 live 集合、keepalive 停止与
//! drain 三条路径共用同一套摘除加释放动作。

use super::{release, AttachKey, LivewireAttachments};
use kxed_fabric::NodeId;
use std::collections::HashSet;
use std::time::Instant;

/// 每轮回收上限：peer 消失或 keepalive 停止的批量清理不允许一次性霸占运行时。
const REAP_BATCH: usize = 256;

impl LivewireAttachments {
    /// 周期回收：peer 离开 live 集合的 attachment 优先批量回收，其次回收
    /// keepalive 停止超过 connection_ttl 的条目，每轮受 REAP_BATCH 约束。
    pub(crate) fn reap(&self) {
        let live: HashSet<NodeId> = self
            .fabric
            .live_node_generations()
            .into_iter()
            .map(|(node, _)| node)
            .collect();
        let now = Instant::now();
        let victims = {
            let guard = self.inner.lock().expect("Livewire attachments");
            let mut peer_gone: Vec<AttachKey> = guard
                .iter()
                .filter(|(key, _)| !live.contains(&key.source))
                .map(|(key, _)| *key)
                .collect();
            peer_gone.truncate(REAP_BATCH);
            let remaining = REAP_BATCH.saturating_sub(peer_gone.len());
            peer_gone.extend(
                guard
                    .iter()
                    .filter(|(key, connection)| {
                        live.contains(&key.source)
                            && now.duration_since(connection.last_seen) > self.connection_ttl
                    })
                    .map(|(key, _)| *key)
                    .take(remaining),
            );
            peer_gone
        };
        for key in victims {
            if let Some(removed) = self.remove(key) {
                release(self.runtime.as_ref(), removed);
            }
        }
    }

    /// drain / shutdown 时全部回收：drain 中的进程不再为远端连接保活 page。
    pub(crate) fn reap_all(&self) {
        for key in self
            .inner
            .lock()
            .expect("Livewire attachments")
            .keys()
            .copied()
            .collect::<Vec<_>>()
        {
            if let Some(removed) = self.remove(key) {
                release(self.runtime.as_ref(), removed);
            }
        }
    }
}
