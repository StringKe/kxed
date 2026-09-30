//! owner 侧远端 WS 连接登记表：接入节点经 mesh 代理过来的连接在这里附着，
//! 回收由 detach、keepalive 停止与 peer 离开 live 集合三条路径共同保证。

mod reap;

use super::failure::InboundFailure;
use super::socket::push_pump;
use super::stream::stage::{inline_or_stream, StreamStage};
use super::wire::{LcHeader, LcReply};
use crate::mesh::{LivecellMesh, OwnerId};
use crate::metrics::LivecellMetrics;
use crate::socket::Echoed;
use bytes::Bytes;
use kxed_livecell::{ClientMessage, ConnectOutcome, LivecellRuntime, RuntimeError, Viewer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Semaphore};
use tokio::task::AbortHandle;

/// attachment 的身份：接入节点进程 epoch 与它的本地 WS 通道号共同保证
/// 接入节点重启后旧记录不会被新连接误命中，epoch 不匹配等同查无此连接。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AttachKey {
    source: OwnerId,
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

pub(crate) struct LivecellAttachments {
    mesh: Arc<dyn LivecellMesh>,
    runtime: Arc<LivecellRuntime>,
    max_attachments: usize,
    connection_ttl: Duration,
    stage: Arc<StreamStage>,
    push_budget: Arc<Semaphore>,
    metrics: Arc<LivecellMetrics>,
    /// begin_drain 之后不再接纳新的远端连接：接入节点收到 Draining 后让浏览器迁往存活节点。
    closed: AtomicBool,
    inner: Mutex<HashMap<AttachKey, AttachedConnection>>,
}

/// 推送泵的依赖集合；字段对 socket.rs（泵的执行体）可见。
pub(crate) struct PumpDeps {
    pub(super) runtime: Arc<LivecellRuntime>,
    pub(super) mesh: Arc<dyn LivecellMesh>,
    pub(super) epoch: [u8; 8],
    pub(super) target: OwnerId,
    pub(super) channel: u64,
    pub(super) session: String,
    pub(super) current_page: Arc<Mutex<String>>,
    pub(super) viewer: Viewer,
    pub(super) receiver: broadcast::Receiver<kxed_livecell::SessionPush>,
    pub(super) budget: Arc<Semaphore>,
    pub(super) metrics: Arc<LivecellMetrics>,
}

impl LivecellAttachments {
    pub(crate) fn new(
        mesh: Arc<dyn LivecellMesh>,
        runtime: Arc<LivecellRuntime>,
        max_attachments: usize,
        connection_ttl: Duration,
        stage: Arc<StreamStage>,
        push_budget: Arc<Semaphore>,
        metrics: Arc<LivecellMetrics>,
    ) -> Self {
        Self {
            mesh,
            runtime,
            max_attachments,
            connection_ttl,
            stage,
            push_budget,
            metrics,
            closed: AtomicBool::new(false),
            inner: Mutex::new(HashMap::new()),
        }
    }

    /// WS 代理握手：执行与本地路径完全相同的 runtime.connect，成功后登记
    /// attachment 并 spawn 推送泵；Remount 信号直接回传，不产生 attachment。
    /// 缺 source 的帧是畸形的 mesh 投递，按 Busy 让接入节点关闭连接。
    pub(crate) async fn connect(
        &self,
        header: &LcHeader,
        source: Option<OwnerId>,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let Some(source) = source else {
            return Ok((LcReply::Busy, Bytes::new()));
        };
        if self.closed.load(Ordering::Acquire) {
            return Ok((LcReply::Draining, Bytes::new()));
        }
        if self.len() >= self.max_attachments {
            return Ok((LcReply::Busy, Bytes::new()));
        }
        let message = decode(self.runtime.as_ref(), payload)?;
        let viewer = header.viewer();
        let echo = Echoed::of(&message);
        match self.runtime.connect(message, &viewer).await {
            Ok(ConnectOutcome::Remount(signal)) => {
                let body = self
                    .runtime
                    .encode_response(&signal)
                    .map_err(InboundFailure::Runtime)?;
                self.reply(body)
            }
            Ok(ConnectOutcome::Attached(connected)) => {
                let body = self
                    .runtime
                    .encode_response(&connected.response)
                    .map_err(InboundFailure::Runtime)?;
                if !self.attach(source, header.epoch, header.channel, viewer, connected) {
                    let reply = if self.closed.load(Ordering::Acquire) {
                        LcReply::Draining
                    } else {
                        LcReply::Busy
                    };
                    return Ok((reply, Bytes::new()));
                }
                self.reply(body)
            }
            Ok(_) => Ok((LcReply::Busy, Bytes::new())),
            Err(error) => self.reject(&echo, error),
        }
    }

    /// 代理连接上的浏览器帧：与本地 connected_loop 同序（先 touch 再 handle），navigate 换页在 owner 内部完成 transfer_connection。
    /// 查无 attachment 回 Missing，接入节点据此发 Remount 帧后关闭；
    /// drain 回收后查无回 Draining，接入节点按本机下线处置而不是按 page 失效处置。
    pub(crate) async fn message(
        &self,
        header: &LcHeader,
        source: Option<OwnerId>,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let Some(source) = source else {
            return Ok((LcReply::Missing, Bytes::new()));
        };
        let Some(state) = self.touch(source, header.epoch, header.channel) else {
            let vacant = if self.closed.load(Ordering::Acquire) {
                LcReply::Draining
            } else {
                LcReply::Missing
            };
            return Ok((vacant, Bytes::new()));
        };
        let message = decode(self.runtime.as_ref(), payload)?;
        let echo = Echoed::of(&message);
        let response = match crate::handle_detached(&self.runtime, message, &state.viewer).await {
            Ok(response) => response,
            Err(error) => return self.reject(&echo, error),
        };
        let mut page = state.current_page.lock().expect("Livecell current page");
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
        self.reply(body)
    }

    /// 代理帧的回复与 render 同路：超过 LC_INLINE_BYTES 的整帧必须走 stream，
    /// 否则 owner 已执行完命令而接入节点永远拿不到新 revision。
    fn reply(&self, body: Vec<u8>) -> Result<(LcReply, Bytes), InboundFailure> {
        inline_or_stream(200, None, Bytes::from(body), &self.stage).map_err(InboundFailure::from)
    }

    /// 与本地连接同一套命令级拒绝：接入节点把 200 回执原样写回浏览器，代理会话继续。
    fn reject(
        &self,
        echo: &Echoed,
        error: RuntimeError,
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        match echo.rejection(&error) {
            Some(body) => self.reply(body.to_vec()),
            None => Err(error.into()),
        }
    }

    /// ask 路径的兼容入口：缺 source 的帧直接空应答。
    pub(crate) fn detach_from_header(
        &self,
        header: &LcHeader,
        source: Option<OwnerId>,
    ) -> (LcReply, Bytes) {
        if let Some(source) = source {
            self.detach(source, header.epoch, header.channel);
        }
        (inline_ok(), Bytes::new())
    }

    /// 浏览器关闭后的收尾（tell 路径）：解除 attachment、停泵并归还连接计数。
    pub(crate) fn detach(&self, source: OwnerId, epoch: [u8; 8], channel: u64) {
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
    pub(crate) fn keepalive(&self, source: OwnerId, epoch: [u8; 8], channel: u64) {
        let Some(state) = self.touch(source, epoch, channel) else {
            return;
        };
        let page = state.current_page.lock().expect("Livecell current page");
        let _ = self.runtime.touch_connection(&state.session, &page);
    }

    fn touch(&self, source: OwnerId, epoch: [u8; 8], channel: u64) -> Option<TouchedState> {
        let mut guard = self.inner.lock().expect("Livecell attachments");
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
            .expect("Livecell attachments")
            .remove(&key)
    }

    fn len(&self) -> usize {
        self.inner.lock().expect("Livecell attachments").len()
    }

    /// 容量在 connect 之后可能已被并发握手占满：此时立即按未附着处理，
    /// 归还刚建立的连接计数。
    fn attach(
        &self,
        source: OwnerId,
        epoch: [u8; 8],
        channel: u64,
        viewer: Viewer,
        connected: kxed_livecell::ConnectedPage,
    ) -> bool {
        let current_page = Arc::new(Mutex::new(connected.page.clone()));
        // 回推帧写接入节点的 epoch 而不是 owner 自己的：接入节点重启后通道号从 1
        // 重新分配，不带来源 epoch 就会把旧会话的整份渲染投给新连上的浏览器。
        let pump = tokio::spawn(crate::as_viewer(
            &viewer,
            push_pump(PumpDeps {
                runtime: self.runtime.clone(),
                mesh: self.mesh.clone(),
                epoch,
                target: source,
                channel,
                session: connected.session.clone(),
                current_page: current_page.clone(),
                viewer: viewer.clone(),
                receiver: connected.receiver,
                budget: self.push_budget.clone(),
                metrics: self.metrics.clone(),
            }),
        ))
        .abort_handle();
        let mut guard = self.inner.lock().expect("Livecell attachments");
        if guard.len() >= self.max_attachments || self.closed.load(Ordering::Acquire) {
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
}

struct TouchedState {
    session: String,
    current_page: Arc<Mutex<String>>,
    viewer: Viewer,
}
fn inline_ok() -> LcReply {
    LcReply::Inline {
        http_status: 200,
        session: None,
    }
}

fn decode(runtime: &LivecellRuntime, payload: &[u8]) -> Result<ClientMessage, InboundFailure> {
    runtime
        .decode_message(payload)
        .map_err(|_| InboundFailure::Runtime(RuntimeError::InvalidMessage))
}

fn release(runtime: &LivecellRuntime, removed: AttachedConnection) {
    removed.pump.abort();
    let page = removed
        .current_page
        .lock()
        .expect("Livecell current page")
        .clone();
    runtime.disconnect(&removed.session, &page);
}
