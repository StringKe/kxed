//! 接入节点侧转发器：按 Pinned tag 归址，单跳 ask owner，原始字节直进直出。

mod attach;
mod body;
mod budget;
mod codec;
mod failure;
mod inbound;
mod socket;
mod stage;
mod wire;

pub(crate) use attach::LivewireAttachments;
pub(crate) use body::{
    gone_response_body, lagged_push_body, unavailable_response_body, upload_gone_body,
};
pub(crate) use budget::{Admission, AdmissionRejected};
pub(crate) use codec::{assets_from_descriptors, effect_from_value, effect_to_value};
pub(crate) use failure::{ForwardFailure, InboundFailure};
pub(crate) use inbound::LivewireInbound;
pub(crate) use stage::StreamStage;
pub(crate) use wire::ForwardWireError;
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
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use kxed_fabric::{AskErr, NodeId};
use kxed_livewire::{Layout, LivewireRuntime, Viewer};
use std::sync::Arc;
use std::time::Duration;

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
        Self {
            channels: Arc::new(LivewireChannels::new(max_channels)),
            attachments: Arc::new(LivewireAttachments::new(
                fabric.clone(),
                runtime.clone(),
                max_attachments,
                connection_ttl,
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
        }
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
        self.record_admission(self.gate.admit(Some(&session_key(channel))).await)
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

    /// 带 WS 通道号的 ask：channel 非 0 表示来自接入节点的代理会话，
    /// owner 侧据此与 HTTP 转发的 LwMessage 分流。
    pub(crate) async fn fetch_stream(
        &self,
        node: NodeId,
        reply: &LwReply,
        viewer: &Viewer,
    ) -> Result<(u16, Option<String>, Bytes), ForwardFailure> {
        let LwReply::Stream {
            http_status,
            session,
            stream,
            chunks,
            ..
        } = reply
        else {
            return Err(ForwardFailure::Wire(ForwardWireError::Payload));
        };
        let mut slots: Vec<Option<Bytes>> = vec![None; *chunks as usize];
        let this = &self;
        let requests = (0..*chunks).map(|index| async move {
            let op = LwOp::Fetch {
                stream: *stream,
                index,
            };
            (index, this.ask_owner(node, op, viewer, Bytes::new()).await)
        });
        let mut buffered =
            futures_util::stream::iter(requests).buffer_unordered(this.stream_window);
        // 单轮 ask 的 timeout 不约束整条多轮拉取：没有总预算时 205 个块可以合法地
        // 拖过浏览器 8s 命令超时，也拖过 owner 侧暂存条目的 STREAM_TTL。
        let collected = tokio::time::timeout(self.stream_budget(), async {
            while let Some((index, result)) = buffered.next().await {
                let (_, chunk) = result?;
                slots[index as usize] = Some(chunk);
            }
            Ok::<(), ForwardFailure>(())
        })
        .await;
        match collected {
            Ok(result) => result?,
            Err(_) => return Err(ForwardFailure::Ask(AskErr::Timeout)),
        }
        if slots.iter().any(Option::is_none) {
            return Err(ForwardFailure::Ask(AskErr::Interrupted));
        }
        let mut body = BytesMut::new();
        for chunk in slots.into_iter().flatten() {
            body.extend_from_slice(&chunk);
        }
        Ok((*http_status, session.clone(), body.freeze()))
    }

    /// 整条 fetch_stream 的总预算：owner 侧暂存条目按 STREAM_TTL 淘汰，
    /// 超过它继续拉只会拿到 StreamGone，不如按 Timeout 一次收口。
    fn stream_budget(&self) -> Duration {
        self.timeout.max(stage::STREAM_TTL)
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
