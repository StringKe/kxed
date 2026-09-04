//! owner 侧远端 WS 连接登记表：接入节点经 mesh 代理过来的连接在这里附着，
//! 回收由 detach、keepalive 停止与 peer 离开 live 集合三条路径共同保证。

use super::failure::InboundFailure;
use super::socket::push_pump;
use super::wire::{LwHeader, LwReply};
use crate::FabricHandle;
use bytes::Bytes;
use kxed_fabric::NodeId;
use kxed_livewire::{ClientMessage, ConnectOutcome, LivewireRuntime, RuntimeError, Viewer};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tokio::task::AbortHandle;

/// attachment 的身份：接入节点进程 epoch 与它的本地 WS 通道号共同保证
/// 接入节点重启后旧记录不会被新连接误命中，epoch 不匹配等同查无此连接。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AttachKey {
    source: NodeId,
    epoch: [u8; 8],
    channel: u64,
}

struct AttachedConnection {
    session: String,
    current_page: Arc<Mutex<String>>,
    viewer: Viewer,
    last_seen: Instant,
    pump: AbortHandle,
}

/// 每轮回收上限：peer 消失或 keepalive 停止的批量清理不允许一次性霸占运行时。
const REAP_BATCH: usize = 256;

pub(crate) struct LivewireAttachments {
    fabric: FabricHandle,
    runtime: Arc<LivewireRuntime>,
    max_attachments: usize,
    connection_ttl: Duration,
    inner: Mutex<HashMap<AttachKey, AttachedConnection>>,
}

/// 推送泵的依赖集合；字段对 socket.rs（泵的执行体）可见。
pub(crate) struct PumpDeps {
    pub(super) runtime: Arc<LivewireRuntime>,
    pub(super) fabric: FabricHandle,
    pub(super) epoch: [u8; 8],
    pub(super) target: NodeId,
    pub(super) channel: u64,
    pub(super) session: String,
    pub(super) current_page: Arc<Mutex<String>>,
    pub(super) viewer: Viewer,
    pub(super) receiver: broadcast::Receiver<kxed_livewire::SessionPush>,
}

impl LivewireAttachments {
    pub(crate) fn new(
        fabric: FabricHandle,
        runtime: Arc<LivewireRuntime>,
        max_attachments: usize,
        connection_ttl: Duration,
    ) -> Self {
        Self {
            fabric,
            runtime,
            max_attachments,
            connection_ttl,
            inner: Mutex::new(HashMap::new()),
        }
    }

    /// WS 代理握手：执行与本地路径完全相同的 runtime.connect，成功后登记
    /// attachment 并 spawn 推送泵；Remount 信号直接回传，不产生 attachment。
    /// 缺 source 的帧是畸形的 mesh 投递，按 Busy 让接入节点关闭连接。
    pub(crate) async fn connect(
        &self,
        header: &LwHeader,
        source: Option<NodeId>,
        payload: &[u8],
    ) -> Result<(LwReply, Bytes), InboundFailure> {
        let Some(source) = source else {
            return Ok((LwReply::Busy, Bytes::new()));
        };
        if self.len() >= self.max_attachments {
            return Ok((LwReply::Busy, Bytes::new()));
        }
        let message = decode(self.runtime.as_ref(), payload)?;
        match self.runtime.connect(message, &header.viewer()).await {
            Ok(ConnectOutcome::Remount(signal)) => {
                let body = self
                    .runtime
                    .encode_response(&signal)
                    .map_err(InboundFailure::Runtime)?;
                Ok((inline_ok(), Bytes::from(body)))
            }
            Ok(ConnectOutcome::Attached(connected)) => {
                let body = self
                    .runtime
                    .encode_response(&connected.response)
                    .map_err(InboundFailure::Runtime)?;
                if !self.attach(
                    source,
                    header.epoch,
                    header.channel,
                    header.viewer(),
                    connected,
                ) {
                    return Ok((LwReply::Busy, Bytes::new()));
                }
                Ok((inline_ok(), Bytes::from(body)))
            }
            Ok(_) => Ok((LwReply::Busy, Bytes::new())),
            Err(error) => Err(error.into()),
        }
    }

    /// 代理连接上的浏览器帧：与本地 connected_loop 同序（先 touch 再 handle），
    /// navigate 换页在 owner 内部完成 transfer_connection，接入节点不感知。
    /// 查无 attachment 回 Missing，接入节点据此发 Remount 帧后关闭。
    pub(crate) async fn message(
        &self,
        header: &LwHeader,
        source: Option<NodeId>,
        payload: &[u8],
    ) -> Result<(LwReply, Bytes), InboundFailure> {
        let Some(source) = source else {
            return Ok((LwReply::Missing, Bytes::new()));
        };
        let Some(state) = self.touch(source, header.epoch, header.channel) else {
            return Ok((LwReply::Missing, Bytes::new()));
        };
        let message = decode(self.runtime.as_ref(), payload)?;
        let response = self.runtime.handle(message, &state.viewer).await?;
        let mut page = state.current_page.lock().expect("Livewire current page");
        if response.page != *page {
            self.runtime
                .transfer_connection(&state.session, &page, &response.page)?;
            *page = response.page.clone();
        }
        drop(page);
        let body = self
            .runtime
            .encode_response(&response)
            .map_err(InboundFailure::Runtime)?;
        Ok((inline_ok(), Bytes::from(body)))
    }

    /// ask 路径的兼容入口：缺 source 的帧直接空应答。
    pub(crate) fn detach_from_header(
        &self,
        header: &LwHeader,
        source: Option<NodeId>,
    ) -> (LwReply, Bytes) {
        if let Some(source) = source {
            self.detach(source, header.epoch, header.channel);
        }
        (inline_ok(), Bytes::new())
    }

    /// 浏览器关闭后的收尾（tell 路径）：解除 attachment、停泵并归还连接计数。
    pub(crate) fn detach(&self, source: NodeId, epoch: [u8; 8], channel: u64) {
        if let Some(removed) = self.remove(AttachKey {
            source,
            epoch,
            channel,
        }) {
            release(self.runtime.as_ref(), removed);
        }
    }

    /// keepalive tell：接入节点周期空载 Message，刷新 attachment 与 page lease
    /// 的 connection_seen，使「接入节点还活着但浏览器无帧」不触发 ttl 回收。
    pub(crate) fn keepalive(&self, source: NodeId, epoch: [u8; 8], channel: u64) {
        let Some(state) = self.touch(source, epoch, channel) else {
            return;
        };
        let page = state.current_page.lock().expect("Livewire current page");
        let _ = self.runtime.touch_connection(&state.session, &page);
    }

    fn touch(&self, source: NodeId, epoch: [u8; 8], channel: u64) -> Option<TouchedState> {
        let mut guard = self.inner.lock().expect("Livewire attachments");
        let connection = guard.get_mut(&AttachKey {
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

    fn remove(&self, key: AttachKey) -> Option<AttachedConnection> {
        self.inner
            .lock()
            .expect("Livewire attachments")
            .remove(&key)
    }

    fn len(&self) -> usize {
        self.inner.lock().expect("Livewire attachments").len()
    }

    /// 容量在 connect 之后可能已被并发握手占满：此时立即按未附着处理，
    /// 归还刚建立的连接计数。
    fn attach(
        &self,
        source: NodeId,
        epoch: [u8; 8],
        channel: u64,
        viewer: Viewer,
        connected: kxed_livewire::ConnectedPage,
    ) -> bool {
        let current_page = Arc::new(Mutex::new(connected.page.clone()));
        // 回推帧写接入节点的 epoch 而不是 owner 自己的：接入节点重启后通道号从 1
        // 重新分配，不带来源 epoch 就会把旧会话的整份渲染投给新连上的浏览器。
        let pump = tokio::spawn(push_pump(PumpDeps {
            runtime: self.runtime.clone(),
            fabric: self.fabric.clone(),
            epoch,
            target: source,
            channel,
            session: connected.session.clone(),
            current_page: current_page.clone(),
            viewer: viewer.clone(),
            receiver: connected.receiver,
        }))
        .abort_handle();
        let mut guard = self.inner.lock().expect("Livewire attachments");
        if guard.len() >= self.max_attachments {
            drop(guard);
            pump.abort();
            self.runtime.disconnect(&connected.session, &connected.page);
            return false;
        }
        guard.insert(
            AttachKey {
                source,
                epoch,
                channel,
            },
            AttachedConnection {
                session: connected.session,
                current_page,
                viewer,
                last_seen: Instant::now(),
                pump,
            },
        );
        true
    }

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

struct TouchedState {
    session: String,
    current_page: Arc<Mutex<String>>,
    viewer: Viewer,
}

fn inline_ok() -> LwReply {
    LwReply::Inline {
        http_status: 200,
        session: None,
    }
}

fn decode(runtime: &LivewireRuntime, payload: &[u8]) -> Result<ClientMessage, InboundFailure> {
    runtime
        .decode_message(payload)
        .map_err(|_| InboundFailure::Runtime(RuntimeError::InvalidMessage))
}

fn release(runtime: &LivewireRuntime, removed: AttachedConnection) {
    removed.pump.abort();
    let page = removed
        .current_page
        .lock()
        .expect("Livewire current page")
        .clone();
    runtime.disconnect(&removed.session, &page);
}
