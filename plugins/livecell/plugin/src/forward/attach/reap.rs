//! attachment 的周期回收、入口关闭与全量回收：peer 离开 live 集合、keepalive
//! 停止与 drain 三条路径共用同一套摘除加释放动作。

use super::{release, AttachKey, LivecellAttachments};
use crate::mesh::OwnerId;
use std::collections::HashSet;
use std::time::Instant;

/// 每轮回收上限：peer 消失或 keepalive 停止的批量清理不允许一次性霸占运行时。
const REAP_BATCH: usize = 256;

impl LivecellAttachments {
    /// 周期回收：peer 离开 live 集合的 attachment 优先批量回收，其次回收
    /// keepalive 停止超过 connection_ttl 的条目，每轮受 REAP_BATCH 约束。
    pub(crate) fn reap(&self) {
        let live: HashSet<OwnerId> = self.mesh.live_owners().into_iter().collect();
        let now = Instant::now();
        let victims = {
            let guard = self.inner.lock().expect("Livecell attachments");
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

    /// begin_drain 只关入口：已附着的远端连接继续服务到 drain 才回收。
    pub(crate) fn close(&self) {
        self.closed
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// drain / shutdown 时全部回收：drain 中的进程不再为远端连接保活 page。
    pub(crate) fn reap_all(&self) {
        // 先关入口再清表：attach 在同一把锁内复查该标记，清表之后不会再有新条目插入。
        self.close();
        let removed: Vec<_> = self
            .inner
            .lock()
            .expect("Livecell attachments")
            .drain()
            .map(|(_, connection)| connection)
            .collect();
        for connection in removed {
            release(self.runtime.as_ref(), connection);
        }
    }
}
