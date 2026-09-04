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
pub(crate) use inbound::LivewireInbound;
pub(crate) use sequence::RelaySequencer;
pub(crate) use stage::StreamStage;
pub(crate) use wire::{
    LwHeader, LwMessage, LwNotificationAction, LwNotify, LwOp, LwRelay, LwRelayBody,
    LwRelayDelivery, LwRelayTarget, LwRender, LwReply, LwUploadAuth, LwUploadCommit,
    LwUploadCredentials, LW_INLINE_BYTES,
};

use super::placement::{FabricAddressing, FabricPlacement, Locality};
use super::socket::LivewireChannels;
use crate::runtime::metrics::livewire::{ForwardOp, ForwardOutcome, LivewireMetrics};
use crate::FabricHandle;
use budget::AdmissionGate;
use bytes::Bytes;
use kxed_fabric::NodeId;
use kxed_livewire::{Layout, LivewireRuntime, Viewer};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Semaphore};

pub(crate) const RETRY_AFTER: &str = "1";

pub(crate) use crate::runtime::metrics::livewire::RemountOutcome;

pub(crate) struct LivewireForward {
    fabric: FabricHandle,
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    placement: FabricPlacement,
    addressing: Arc<FabricAddressing>,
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
    relay_tx: mpsc::Sender<(NodeId, LwRelayBody)>,
    relay_rx: Mutex<Option<mpsc::Receiver<(NodeId, LwRelayBody)>>>,
    sequencer: Arc<RelaySequencer>,
}

impl LivewireForward {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        fabric: FabricHandle,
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
        let addressing = Arc::new(FabricAddressing::new(fabric.clone()));
        let placement = FabricPlacement::new(fabric.clone(), gone_grace, metrics.clone());
        let stage = Arc::new(StreamStage::new(stream_budget_bytes, stage::STREAM_TTL));
        let epoch = body::entropy_epoch();
        // 回推面自带配额：泵是每条 attachment 一个，配额是全进程一份，
        // 不设它就等于让回推与 Task/Resident 抢同一份 per-peer 信用。
        let push_budget = Arc::new(Semaphore::new(max_inflight));
        let (relay_tx, relay_rx) = mpsc::channel(max_inflight);
        Self {
            channels: Arc::new(LivewireChannels::new(max_channels)),
            attachments: Arc::new(LivewireAttachments::new(
                fabric.clone(),
                runtime.clone(),
                max_attachments,
                connection_ttl,
                stage.clone(),
                push_budget,
            )),
            fabric,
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

    pub(crate) fn relay_tx(&self) -> mpsc::Sender<(NodeId, LwRelayBody)> {
        self.relay_tx.clone()
    }

    /// 入站泵只在 start 期取一次：receiver 是唯一的，取走后其余调用拿到 None。
    pub(crate) fn take_relay_rx(&self) -> Option<mpsc::Receiver<(NodeId, LwRelayBody)>> {
        self.relay_rx
            .lock()
            .expect("Livewire relay receiver")
            .take()
    }

    pub(crate) fn addressing(&self) -> Arc<FabricAddressing> {
        self.addressing.clone()
    }

    pub(crate) fn stage(&self) -> Arc<StreamStage> {
        self.stage.clone()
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
        self.fabric.subscribe_membership()
    }

    /// 本机之外的存活节点：作废广播按它逐个 tell，本机的同名 page 由 engine
    /// 在 remount 内部自己回收。
    pub(crate) fn live_peers(&self) -> Vec<NodeId> {
        let local = self.fabric.local_id();
        self.fabric
            .live_nodes()
            .into_iter()
            .filter(|node| *node != local)
            .collect()
    }

    pub(crate) fn tell_relay(&self, peer: NodeId, payload: Bytes) -> bool {
        let header = LwHeader::from_viewer(self.epoch, LwOp::Relay, &Viewer::anonymous());
        let Ok(metadata) = header.encode() else {
            return false;
        };
        self.fabric
            .tell_segmented(
                kxed_fabric::Dest::Node(peer),
                kxed_fabric::KIND_LIVEWIRE,
                metadata,
                payload,
            )
            .is_ok()
    }

    pub(crate) fn node_live(&self, node: NodeId) -> bool {
        self.fabric
            .live_node_generations()
            .iter()
            .any(|(live, _)| *live == node)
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
        node: NodeId,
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
