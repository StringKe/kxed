//! attachment 的周期回收、入口关闭与全量回收：peer 离开 live 集合、keepalive
//! 停止与 drain 三条路径共用同一套摘除、释放与回告动作。

use super::{AttachKey, LivecellAttachments};
use crate::mesh::OwnerId;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// 每轮回收上限：peer 消失或 keepalive 停止的批量清理不允许一次性霸占运行时。
const REAP_BATCH: usize = 256;

impl LivecellAttachments {
    /// 周期回收：离开 live 集合满保持期的来源优先批量回收，其次回收
    /// keepalive 停止超过 connection_idle_timeout 的条目，每轮受 REAP_BATCH 约束。
    pub(crate) fn reap(&self) {
        self.reap_at(Instant::now());
    }

    pub(super) fn reap_at(&self, now: Instant) {
        let live: HashSet<OwnerId> = self.mesh.live_owners().into_iter().collect();
        let hold = self.leave_hold();
        let evicted: Vec<_> = {
            let mut guard = self.inner.lock().expect("Livecell attachments");
            let table = &mut *guard;
            let previous = std::mem::take(&mut table.absent);
            table.absent = table
                .attached
                .keys()
                .map(|key| key.source)
                .filter(|source| !live.contains(source))
                .map(|source| (source, previous.get(&source).copied().unwrap_or(now)))
                .collect();
            table
                .detached
                .retain(|_, at| now.duration_since(*at) < self.connection_idle_timeout);
            let departed = |key: &AttachKey, last_seen: Instant| {
                table
                    .absent
                    .get(&key.source)
                    .is_some_and(|since| now.duration_since(*since) >= hold && last_seen <= *since)
            };
            let mut victims: Vec<AttachKey> = table
                .attached
                .iter()
                .filter(|(key, connection)| departed(key, connection.last_seen))
                .map(|(key, _)| *key)
                .take(REAP_BATCH)
                .collect();
            let remaining = REAP_BATCH.saturating_sub(victims.len());
            victims.extend(
                table
                    .attached
                    .iter()
                    .filter(|(key, connection)| {
                        !departed(key, connection.last_seen)
                            && now.duration_since(connection.last_seen)
                                > self.connection_idle_timeout
                    })
                    .map(|(key, _)| *key)
                    .take(remaining),
            );
            victims
                .into_iter()
                .filter_map(|key| table.attached.remove(&key).map(|removed| (key, removed)))
                .collect()
        };
        for (key, removed) in evicted {
            self.evict(key, removed);
        }
    }

    /// 缺席必须持续一个离开保持期，且这期间没有收到该连接的任何帧，才判定来源真正离开。
    fn leave_hold(&self) -> Duration {
        crate::forward::leave_hold(self.connection_idle_timeout)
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
            .attached
            .drain()
            .collect();
        for (key, connection) in removed {
            self.evict(key, connection);
        }
    }
}
