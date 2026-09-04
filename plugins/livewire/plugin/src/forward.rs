//! 接入节点侧转发器：按 Pinned tag 归址，单跳 ask owner，原始字节直进直出。

mod attach;
mod body;
mod budget;
mod codec;
mod failure;
mod inbound;
mod sequence;
mod socket;
mod stage;
mod stream;
mod wire;

pub(crate) use attach::LivewireAttachments;
pub(crate) use body::{
    gone_response_body, lagged_push_body, unavailable_response_body, upload_gone_body,
};
pub(crate) use budget::{Admission, AdmissionRejected};
pub(crate) use codec::{assets_from_descriptors, effect_from_value, effect_to_value};
pub(crate) use failure::{ForwardFailure, InboundFailure};
pub use inbound::{InboxFuture, LivewireInbound};
pub(crate) use sequence::RelaySequencer;
pub(crate) use stage::StreamStage;
pub(crate) use wire::{
    LwHeader, LwMessage, LwNotificationAction, LwNotify, LwOp, LwRelay, LwRelayBody,
    LwRelayDelivery, LwRelayTarget, LwRender, LwReply, LwUploadAuth, LwUploadCommit,
    LwUploadCredentials, LW_INLINE_BYTES,
};

use super::mesh::{LivewireMesh, OwnerId};
use super::metrics::{ForwardOp, ForwardOutcome, LivewireMetrics};
use super::placement::{Locality, MeshAddressing, MeshPlacement};
use super::socket::LivewireChannels;
use budget::AdmissionGate;
use bytes::Bytes;
use kxed_livewire::{Layout, LivewireRuntime, Viewer};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Semaphore};

pub(crate) const RETRY_AFTER: &str = "1";

pub(crate) use super::metrics::RemountOutcome;

/// 接入进程侧转发器。host 注入的 mesh 是它对外的唯一投递面，N=1 与 N>1
/// 走同一条代码路径，只是 mesh 实现不同。
pub struct LivewireForward {
    mesh: Arc<dyn LivewireMesh>,
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    placement: MeshPlacement,
    addressing: Arc<MeshAddressing>,
    stage: Arc<StreamStage>,
    gate: Arc<AdmissionGate>,
    metrics: Arc<LivewireMetrics>,
    channels: Arc<LivewireChannels>,
    attachments: Arc<LivewireAttachments>,
    epoch: [u8; 8],
    timeout: Duration,
    stream_window: usize,
    connection_ttl: Duration,
    recovery: bool,
    trusted_forwarded: bool,
    max_inflight: usize,
    relay_tx: mpsc::Sender<(OwnerId, LwRelayBody)>,
    relay_rx: Mutex<Option<mpsc::Receiver<(OwnerId, LwRelayBody)>>>,
    sequencer: Arc<RelaySequencer>,
}

impl LivewireForward {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        mesh: Arc<dyn LivewireMesh>,
        runtime: Arc<LivewireRuntime>,
        layout: Layout,
        gone_grace: Duration,
        timeout: Duration,
        stream_window: usize,
        stream_budget_bytes: usize,
        max_inflight: usize,
        source_rps: usize,
        recovery: bool,
        max_channels: usize,
        max_attachments: usize,
        connection_ttl: Duration,
        trusted_forwarded: bool,
    ) -> Self {
        let metrics = Arc::new(LivewireMetrics::new());
        let addressing = Arc::new(MeshAddressing::new(mesh.clone()));
        let placement = MeshPlacement::new(mesh.clone(), gone_grace, metrics.clone());
        let stage = Arc::new(StreamStage::new(stream_budget_bytes, stage::STREAM_TTL));
        let epoch = body::entropy_epoch();
        // 回推面自带配额：泵是每条 attachment 一个，配额是全进程一份，
        // 不设它就等于让回推与 Task/Resident 抢同一份 per-peer 信用。
        let push_budget = Arc::new(Semaphore::new(max_inflight));
        let (relay_tx, relay_rx) = mpsc::channel(max_inflight);
        Self {
            channels: Arc::new(LivewireChannels::new(max_channels)),
            attachments: Arc::new(LivewireAttachments::new(
                mesh.clone(),
                runtime.clone(),
                max_attachments,
                connection_ttl,
                stage.clone(),
                push_budget,
            )),
            mesh,
            runtime,
            layout,
            placement,
            addressing,
            stage,
            gate: Arc::new(AdmissionGate::new(max_inflight, source_rps)),
            metrics,
            epoch,
            timeout,
            stream_window,
            connection_ttl,
            recovery,
            trusted_forwarded,
            max_inflight,
            relay_tx,
            relay_rx: Mutex::new(Some(relay_rx)),
            sequencer: Arc::new(RelaySequencer::new(max_channels)),
        }
    }

    pub(crate) fn sequencer(&self) -> Arc<RelaySequencer> {
        self.sequencer.clone()
    }

    pub(crate) fn max_inflight(&self) -> usize {
        self.max_inflight
    }

    pub(crate) fn relay_tx(&self) -> mpsc::Sender<(OwnerId, LwRelayBody)> {
        self.relay_tx.clone()
    }

    /// 入站泵只在 start 期取一次：receiver 是唯一的，取走后其余调用拿到 None。
    pub(crate) fn take_relay_rx(&self) -> Option<mpsc::Receiver<(OwnerId, LwRelayBody)>> {
        self.relay_rx
            .lock()
            .expect("Livewire relay receiver")
            .take()
    }

    pub(crate) fn addressing(&self) -> Arc<MeshAddressing> {
        self.addressing.clone()
    }

    pub(crate) fn stage(&self) -> Arc<StreamStage> {
        self.stage.clone()
    }

    /// host 的 /metrics 渲染入口：转发面计数与暂存表计数是同一个 plugin 的
    /// 两组序列，合并在这里输出，host 不需要认识任何一个计数器类型。
    pub fn render_metrics(&self) -> String {
        let mut rendered = self.metrics.render();
        rendered.push_str(&self.stage.render());
        rendered
    }

    pub(crate) fn metrics(&self) -> Arc<LivewireMetrics> {
        self.metrics.clone()
    }

    pub(crate) fn epoch(&self) -> [u8; 8] {
        self.epoch
    }

    pub(crate) fn runtime(&self) -> Arc<LivewireRuntime> {
        self.runtime.clone()
    }

    pub(crate) fn channels(&self) -> Arc<LivewireChannels> {
        self.channels.clone()
    }

    pub(crate) fn attachments(&self) -> Arc<LivewireAttachments> {
        self.attachments.clone()
    }

    pub(crate) fn subscribe_membership(&self) -> tokio::sync::watch::Receiver<u64> {
        self.mesh.subscribe_membership()
    }

    /// 本机之外的存活节点：作废广播按它逐个 tell，本机的同名 page 由 engine
    /// 在 remount 内部自己回收。
    pub(crate) fn live_peers(&self) -> Vec<OwnerId> {
        let local = self.mesh.local_owner();
        self.mesh
            .live_owners()
            .into_iter()
            .filter(|owner| *owner != local)
            .collect()
    }

    pub(crate) fn tell_relay(&self, peer: OwnerId, payload: Bytes) -> bool {
        let header = LwHeader::from_viewer(self.epoch, LwOp::Relay, &Viewer::anonymous());
        let Ok(metadata) = header.encode() else {
            return false;
        };
        self.mesh.tell(peer, metadata, payload).is_ok()
    }

    pub(crate) fn owner_live(&self, owner: OwnerId) -> bool {
        self.mesh.live_owners().contains(&owner)
    }

    pub(crate) fn connection_ttl(&self) -> Duration {
        self.connection_ttl
    }

    pub(crate) fn inbound(&self) -> LivewireInbound {
        LivewireInbound::new(
            self.runtime.clone(),
            self.layout.clone(),
            self.stage(),
            self.metrics(),
            self.attachments.clone(),
        )
    }

    pub(crate) fn locate(&self, token: &str) -> Locality {
        self.placement.locate(token)
    }

    pub(crate) fn recovery_enabled(&self) -> bool {
        self.recovery
    }

    pub(crate) async fn admit(&self, source: Option<&str>) -> Result<Admission, AdmissionRejected> {
        self.record_admission(self.gate.admit(source).await)
    }

    /// WS 代理会话的准入：key 是本机分配的通道号，既不采信客户端 header，
    /// 也不让所有代理会话共享同一个来源桶。
    pub(crate) async fn admit_session(&self, channel: u64) -> Result<Admission, AdmissionRejected> {
        let outcome = self.gate.admit_session(&session_key(channel)).await;
        self.record_admission(outcome)
    }

    pub(crate) async fn admit_session_wait(
        &self,
        channel: u64,
    ) -> Result<Admission, AdmissionRejected> {
        let outcome = self
            .gate
            .admit_wait(&session_key(channel), self.timeout)
            .await;
        self.record_admission(outcome)
    }

    /// 客户端可控 header 只有在运维显式声明 forwarded 可信时才参与分桶，
    /// 语义与 SecurityPlugin 的 trusted proxy 策略一致。
    pub(crate) fn trusts_forwarded(&self) -> bool {
        self.trusted_forwarded
    }

    fn record_admission(
        &self,
        outcome: Result<Admission, AdmissionRejected>,
    ) -> Result<Admission, AdmissionRejected> {
        if let Err(rejected) = &outcome {
            match rejected {
                AdmissionRejected::Inflight => self.metrics.record_inflight_rejected(),
                AdmissionRejected::Rate => self.metrics.record_rate_rejected(),
            }
        }
        outcome
    }

    pub(crate) async fn ask_owner(
        &self,
        node: OwnerId,
        op: LwOp,
        viewer: &Viewer,
        payload: Bytes,
    ) -> Result<(LwReply, Bytes), ForwardFailure> {
        self.ask_socket(node, op, 0, viewer, payload).await
    }

    pub(crate) fn record_failure(&self, op: LwOp, failure: &ForwardFailure) {
        self.metrics
            .record_forward(wire_op_label(op), failure.outcome());
    }

    pub(crate) fn record_ok(&self, op: LwOp) {
        self.metrics
            .record_forward(wire_op_label(op), ForwardOutcome::Ok);
    }
}

fn session_key(channel: u64) -> String {
    format!("ws:{channel}")
}

pub(crate) fn wire_op_label(op: LwOp) -> ForwardOp {
    match op {
        LwOp::Render => ForwardOp::Render,
        LwOp::Message => ForwardOp::Message,
        LwOp::Connect => ForwardOp::Connect,
        LwOp::Detach => ForwardOp::Detach,
        LwOp::UploadAuth => ForwardOp::UploadAuth,
        LwOp::UploadCommit => ForwardOp::UploadCommit,
        LwOp::Notify => ForwardOp::Notify,
        LwOp::NotificationAction => ForwardOp::NotificationAction,
        // Relay 是 tell-only，正常不进 ask 计量；独立成行保证穷举映射不说谎。
        LwOp::Relay => ForwardOp::Relay,
        LwOp::Fetch { .. } => ForwardOp::Fetch,
    }
}
