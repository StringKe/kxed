//! Session 状态与连接握手结果类型。

use super::lease::PageLease;
use super::push::{PushChannel, SessionPush};
use crate::sync::atomic::AtomicUsize;
use crate::{NotificationRecord, ServerMessage, Viewer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::broadcast;

pub(in crate::runtime) struct SessionState {
    pub(in crate::runtime) viewer: Viewer,
    pub(in crate::runtime) pages: HashMap<String, PageLease>,
    pub(in crate::runtime) mailbox: NotificationLane,
    pub(in crate::runtime) channel: PushChannel,
    /// 本 session 全部 page 同时排队或执行的命令数，按 `max_queued_commands_per_session` 封顶。
    pub(in crate::runtime) queued_commands: Arc<AtomicUsize>,
}

/// 锁序：持 lane 锁时可以再取 sessions 锁，持 sessions 锁时不取 lane 锁。
/// 不可变快照用于锁外渲染；提交时核对快照身份，避免过期渲染覆盖并发通知。
pub(in crate::runtime) type NotificationLane = Arc<Mutex<Arc<VecDeque<SessionNotification>>>>;

impl SessionState {
    pub(in crate::runtime) fn live_pages(
        &self,
        now: Instant,
        ttl: std::time::Duration,
        connection_idle_timeout: std::time::Duration,
    ) -> HashSet<String> {
        self.pages
            .iter()
            .filter(|(_, lease)| lease.is_live(now, ttl, connection_idle_timeout))
            .map(|(page, _)| page.clone())
            .collect()
    }
}

#[derive(Clone)]
pub(in crate::runtime) struct SessionNotification {
    pub(in crate::runtime) notification: NotificationRecord,
    pub(in crate::runtime) visible_pages: HashSet<String>,
}

#[derive(Debug)]
pub struct ConnectedPage {
    pub page: String,
    pub session: String,
    pub response: ServerMessage,
    pub receiver: broadcast::Receiver<SessionPush>,
}

/// WS 握手的结果。Remount 携带一条已通过预算校验的合成响应，宿主把它作为 WS 帧发给浏览器后正常关闭；Attached 是普通握手成功，连接进入推送循环。
#[derive(Debug)]
#[non_exhaustive]
pub enum ConnectOutcome {
    Attached(ConnectedPage),
    Remount(ServerMessage),
}
