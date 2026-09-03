//! 接入节点侧转发器：按 Pinned tag 归址，单跳 ask owner，原始字节直进直出。

mod attach;
mod budget;
mod codec;
mod failure;
mod inbound;
mod socket;
mod stage;
mod wire;

pub(crate) use attach::LivewireAttachments;
pub(crate) use budget::{Admission, AdmissionRejected};
pub(crate) use codec::{assets_from_descriptors, effect_from_value, effect_to_value};
pub(crate) use failure::InboundFailure;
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
use kxed_livewire::{
    Layout, LivewireRuntime, LocalAddressing, PageAddressing, Viewer, PROTOCOL_VERSION,
};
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
    ) -> Self {
        let metrics = Arc::new(LivewireMetrics::new());
        let addressing = Arc::new(FabricAddressing::new(fabric.clone()));
        let placement = FabricPlacement::new(fabric.clone(), gone_grace, metrics.clone());
        let stage = Arc::new(StreamStage::new(stream_budget_bytes, stage::STREAM_TTL));
        let epoch = entropy_epoch();
        Self {
            channels: Arc::new(LivewireChannels::new(max_channels)),
            attachments: Arc::new(LivewireAttachments::new(
                fabric.clone(),
                runtime.clone(),
                epoch,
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
        match self.gate.admit(source).await {
            Ok(admission) => Ok(admission),
            Err(rejected) => {
                match rejected {
                    AdmissionRejected::Inflight => self.metrics.record_inflight_rejected(),
                    AdmissionRejected::Rate => self.metrics.record_rate_rejected(),
                }
                Err(rejected)
            }
        }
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
        while let Some((index, result)) = buffered.next().await {
            let (_, chunk) = result?;
            slots[index as usize] = Some(chunk);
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

    pub(crate) fn record_failure(&self, op: LwOp, failure: &ForwardFailure) {
        self.metrics
            .record_forward(wire_op_label(op), failure.outcome());
    }

    pub(crate) fn record_ok(&self, op: LwOp) {
        self.metrics
            .record_forward(wire_op_label(op), ForwardOutcome::Ok);
    }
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

pub(crate) enum ForwardFailure {
    Wire(ForwardWireError),
    Ask(AskErr),
}

impl ForwardFailure {
    pub(crate) fn outcome(&self) -> ForwardOutcome {
        match self {
            ForwardFailure::Wire(ForwardWireError::HeaderTooLarge) => {
                ForwardOutcome::HeaderTooLarge
            }
            ForwardFailure::Wire(_) => ForwardOutcome::TooLarge,
            ForwardFailure::Ask(ask) => match ask {
                AskErr::Busy | AskErr::Handler(_) | AskErr::Overloaded => ForwardOutcome::Busy,
                AskErr::Timeout => ForwardOutcome::Timeout,
                AskErr::PeerDead => ForwardOutcome::PeerDead,
                AskErr::Closed => ForwardOutcome::Closed,
                AskErr::NoRoute => ForwardOutcome::NoRoute,
                AskErr::TooLarge => ForwardOutcome::TooLarge,
                AskErr::Interrupted => ForwardOutcome::Interrupted,
            },
        }
    }

    pub(crate) fn http_status(&self) -> u16 {
        match self {
            ForwardFailure::Wire(ForwardWireError::HeaderTooLarge) => 503,
            ForwardFailure::Wire(_) => 413,
            ForwardFailure::Ask(_) => 503,
        }
    }
}

/// Missing 与 Gone 才产出 200 + Remount，其余失败保持 503 + Retry-After，
/// 绝不把转发失败洗成重挂。
pub(crate) fn gone_response_body(page: &str, revision: u64) -> Bytes {
    remount_body(page, revision, "gone")
}

pub(crate) fn unavailable_response_body(page: &str, revision: u64) -> Bytes {
    remount_body(page, revision, "unavailable")
}

fn remount_body(page: &str, revision: u64, reason: &'static str) -> Bytes {
    let body = serde_json::json!({
        "version": PROTOCOL_VERSION,
        "page": page,
        "revision": revision,
        "assets": [],
        "effects": [{ "kind": "remount", "reason": reason }],
    });
    Bytes::from(serde_json::to_vec(&body).expect("Livewire remount response JSON"))
}

pub(crate) fn upload_gone_body() -> Bytes {
    let body = serde_json::json!({ "error": { "code": "page_gone" } });
    Bytes::from(serde_json::to_vec(&body).expect("Livewire upload gone JSON"))
}

fn entropy_epoch() -> [u8; 8] {
    // 进程 epoch 只要求每次 boot 不同：复用 engine 熵源铸造一个随机 token，
    // 取其随机半段的前 8 字节。
    let token = LocalAddressing.mint().unwrap_or_default();
    let random = token.as_bytes();
    let start = random.len().saturating_sub(32);
    let mut epoch = [0u8; 8];
    for (slot, index) in epoch.iter_mut().zip(0usize..8usize) {
        let high = hex_nibble(random.get(start + index * 2).copied().unwrap_or(b'0')).unwrap_or(0);
        let low =
            hex_nibble(random.get(start + index * 2 + 1).copied().unwrap_or(b'0')).unwrap_or(0);
        *slot = high * 16 + low;
    }
    epoch
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}
