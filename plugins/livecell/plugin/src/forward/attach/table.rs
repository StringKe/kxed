//! 登记表的逐条操作：接入节点的 Detach 与 keepalive、owner 主动摘除后的回告。

use super::{release, AttachKey, AttachedConnection, LivecellAttachments, TouchedState};
use crate::forward::wire::{LcHeader, LcOp};
use crate::mesh::OwnerId;
use bytes::Bytes;
use kxed_livecell::Viewer;
use std::time::Instant;

impl LivecellAttachments {
    /// 浏览器关闭后的收尾（tell 路径）：解除 attachment、停泵并归还连接计数。
    /// 查无此连接说明 Detach 追上了仍在执行的 Connect，留墓碑让随后的 attach 拒绝。
    pub(crate) fn detach(&self, source: OwnerId, epoch: [u8; 8], channel: u64) {
        let key = AttachKey {
            source,
            epoch,
            channel,
        };
        let removed = {
            let mut guard = self.inner.lock().expect("Livecell attachments");
            let removed = guard.attached.remove(&key);
            if removed.is_none() && guard.detached.len() < self.max_attachments {
                guard.detached.insert(key, Instant::now());
            }
            removed
        };
        if let Some(removed) = removed {
            release(self.runtime.as_ref(), removed);
        }
    }

    /// keepalive tell：接入节点周期空载 Message，刷新 attachment 与 page lease
    /// 的 connection_seen，使「接入节点还活着但浏览器无帧」不触发 ttl 回收。
    /// 查无此连接即 owner 已摘除它：回告接入节点，让浏览器重连而不是静默失去推送。
    pub(crate) fn keepalive(&self, source: OwnerId, epoch: [u8; 8], channel: u64) {
        let Some(state) = self.touch(source, epoch, channel) else {
            self.vacate_relay(AttachKey {
                source,
                epoch,
                channel,
            });
            return;
        };
        let page = state.current_page.lock().expect("Livecell current page");
        let _ = self.runtime.touch_connection(&state.session, &page);
    }

    pub(super) fn touch(
        &self,
        source: OwnerId,
        epoch: [u8; 8],
        channel: u64,
    ) -> Option<TouchedState> {
        let mut guard = self.inner.lock().expect("Livecell attachments");
        let connection = guard.attached.get_mut(&AttachKey {
            source,
            epoch,
            channel,
        })?;
        connection.last_seen = Instant::now();
        Some(TouchedState {
            session: connection.session.clone(),
            current_page: connection.current_page.clone(),
            viewer: connection.viewer.clone(),
        })
    }

    pub(super) fn len(&self) -> usize {
        self.inner
            .lock()
            .expect("Livecell attachments")
            .attached
            .len()
    }

    /// owner 主动摘除（离开保持期满、ttl 耗尽、drain）后的统一收尾：释放连接并回告接入节点。
    pub(super) fn evict(&self, key: AttachKey, removed: AttachedConnection) {
        release(self.runtime.as_ref(), removed);
        self.vacate_relay(key);
    }

    /// 回告帧是 Detach 且写接入节点自己的 epoch：接入节点据此把它与外来 Detach 区分开。
    /// tell 尽力而为，丢失时接入节点的下一次 keepalive 会再触发一次回告。
    fn vacate_relay(&self, key: AttachKey) {
        let header = LcHeader {
            channel: key.channel,
            ..LcHeader::from_viewer(key.epoch, LcOp::Detach, &Viewer::anonymous())
        };
        if let Ok(metadata) = header.encode() {
            let _ = self.mesh.tell(key.source, metadata, Bytes::new());
        }
    }
}
