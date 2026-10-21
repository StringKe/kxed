use super::PresenceRuntime;
use kxed_fabric::Uid;
use std::sync::atomic::Ordering;

/// 只读在线查询。集群视图读本进程的 Fabric presence 表副本，最终一致，窗口见 README「在线查询」。
impl PresenceRuntime {
    /// 本机 owner 以本机连接为准：表项还在而连接已进入 termination 时，推送同样会返回 `Closed`。
    pub fn is_online(&self, uid: &Uid) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        if self.conns.has_live(uid) {
            return true;
        }
        let Some(entry) = self.fabric.presence().get(uid) else {
            return false;
        };
        entry.node != self.fabric.local_id() && self.live_generation(entry.node).is_some()
    }

    pub fn is_online_local(&self, uid: &Uid) -> bool {
        !self.closed.load(Ordering::Acquire) && self.conns.has_live(uid)
    }

    /// 按 live 成员累计 canonical route，membership 已移出、尚未清扫的 owner 不计入。
    pub fn online_count(&self) -> usize {
        if self.closed.load(Ordering::Acquire) {
            return 0;
        }
        let presence = self.fabric.presence();
        self.fabric
            .live_nodes()
            .into_iter()
            .map(|node| presence.owner_count(node))
            .sum()
    }

    pub fn online_count_local(&self) -> usize {
        if self.closed.load(Ordering::Acquire) {
            return 0;
        }
        self.conns.live_uid_count()
    }
}
