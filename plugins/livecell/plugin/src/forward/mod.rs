//! 接入节点侧转发器：按 Pinned tag 归址，单跳 ask owner，原始字节直进直出。

mod attach;
mod budget;
mod failure;
mod inbound;
mod publish;
mod socket;
mod stream;
mod wire;

pub(crate) use attach::LivecellAttachments;
pub(crate) use budget::{Admission, AdmissionGate, AdmissionRejected};
pub(crate) use failure::{ForwardFailure, InboundFailure};
pub(crate) use inbound::ViewerCheck;
pub use inbound::{InboxFuture, LivecellInbound};
pub(crate) use publish::{deliver_publish, publish_relay};
pub(crate) use socket::{RelaySequencer, SeqVerdict};
pub(crate) use stream::stage::StreamStage;
pub(crate) use wire::{assets_from_descriptors, effect_from_value, effect_to_value};
pub(crate) use wire::{
    command_error_body, expired_response_body, gone_response_body, lagged_push_body,
    unavailable_response_body, upload_gone_body,
};
pub(crate) use wire::{
    LcHeader, LcMessage, LcNotificationAction, LcNotify, LcOp, LcRelay, LcRelayBody,
    LcRelayDelivery, LcRelayTarget, LcRender, LcReply, LcUploadAuth, LcUploadCommit,
    LcUploadCredentials, LcUploadRelease, LC_INLINE_BYTES,
};

use super::mesh::{LivecellMesh, OwnerId};
use super::metrics::{ForwardOp, ForwardOutcome, LivecellMetrics};
use super::placement::{Locality, MeshAddressing, MeshPlacement};
use super::socket::LivecellChannels;
use bytes::Bytes;
use kxed_livecell::{Layout, LivecellRuntime, Viewer};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Semaphore};

pub(crate) const RETRY_AFTER: &str = "1";

/// 离开保持期：gossip 视图的一次抖动不能摘掉仍在服务的代理连接，owner 与 relay 两侧用同一时长。
pub(crate) fn leave_hold(connection_ttl: Duration) -> Duration {
    (connection_ttl / 3).max(Duration::from_secs(1))
}

/// 入站 relay：来源 owner、来源进程 epoch 与载荷。
pub(crate) type RelayInbound = (OwnerId, [u8; 8], LcRelayBody);

pub(crate) use super::metrics::RemountOutcome;

/// 接入进程侧转发器。host 注入的 mesh 是它对外的唯一投递面，N=1 与 N>1
/// 走同一条代码路径，只是 mesh 实现不同。
pub struct LivecellForward {
    mesh: Arc<dyn LivecellMesh>,
    runtime: Arc<LivecellRuntime>,
    layout: Layout,
    placement: MeshPlacement,
    addressing: Arc<MeshAddressing>,
    stage: Arc<StreamStage>,
    gate: Arc<AdmissionGate>,
    metrics: Arc<LivecellMetrics>,
    channels: Arc<LivecellChannels>,
    attachments: Arc<LivecellAttachments>,
    epoch: [u8; 8],
    timeout: Duration,
    stream_window: usize,
    connection_ttl: Duration,
    viewers: Arc<ViewerCheck>,
    trusted_forwarded: bool,
    max_inflight: usize,
    relay_tx: mpsc::Sender<RelayInbound>,
    relay_rx: Mutex<Option<mpsc::Receiver<RelayInbound>>>,
    sequencer: Arc<RelaySequencer>,
    relay_warnings: kxed_livecell::WarnWindow,
    channel_warnings: kxed_livecell::WarnWindow,
}

impl LivecellForward {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        mesh: Arc<dyn LivecellMesh>,
        runtime: Arc<LivecellRuntime>,
        layout: Layout,
        gone_grace: Duration,
        timeout: Duration,
        stream_window: usize,
        stream_budget_bytes: usize,
        max_inflight: usize,
        source_rps: usize,
        viewers: Arc<ViewerCheck>,
        max_channels: usize,
        max_attachments: usize,
        connection_ttl: Duration,
        trusted_forwarded: bool,
    ) -> Self {
        let metrics = Arc::new(LivecellMetrics::new());
        let addressing = Arc::new(MeshAddressing::new(mesh.clone()));
        let placement = MeshPlacement::new(mesh.clone(), gone_grace, metrics.clone());
        let stage = Arc::new(StreamStage::new(
            stream_budget_bytes,
            stream::stage_ttl(timeout),
        ));
        let epoch = wire::entropy_epoch();
        // 回推面自带配额：泵是每条 attachment 一个，配额是全进程一份，
        // 不设它就等于让回推与 Task/Resident 抢同一份 per-peer 信用。
        let push_budget = Arc::new(Semaphore::new(max_inflight));
        let (relay_tx, relay_rx) = mpsc::channel(max_inflight);
        Self {
            channels: Arc::new(LivecellChannels::new(max_channels, metrics.clone())),
            attachments: Arc::new(LivecellAttachments::new(
                mesh.clone(),
                runtime.clone(),
                max_attachments,
                connection_ttl,
                stage.clone(),
                push_budget,
                metrics.clone(),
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
            viewers,
            trusted_forwarded,
            max_inflight,
            relay_tx,
            relay_rx: Mutex::new(Some(relay_rx)),
            sequencer: Arc::new(RelaySequencer::new(max_channels)),
            relay_warnings: Default::default(),
            channel_warnings: Default::default(),
        }
    }

    pub(crate) fn relay_warnings(&self) -> &kxed_livecell::WarnWindow {
        &self.relay_warnings
    }

    pub(crate) fn sequencer(&self) -> Arc<RelaySequencer> {
        self.sequencer.clone()
    }

    pub(crate) fn max_inflight(&self) -> usize {
        self.max_inflight
    }

    pub(crate) fn relay_tx(&self) -> mpsc::Sender<RelayInbound> {
        self.relay_tx.clone()
    }

    /// 入站泵只在 start 期取一次：receiver 是唯一的，取走后其余调用拿到 None。
    pub(crate) fn take_relay_rx(&self) -> Option<mpsc::Receiver<RelayInbound>> {
        self.relay_rx
            .lock()
            .expect("Livecell relay receiver")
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

    pub(crate) fn metrics(&self) -> Arc<LivecellMetrics> {
        self.metrics.clone()
    }

    pub(crate) fn epoch(&self) -> [u8; 8] {
        self.epoch
    }

    pub(crate) fn runtime(&self) -> Arc<LivecellRuntime> {
        self.runtime.clone()
    }

    pub(crate) fn attachments(&self) -> Arc<LivecellAttachments> {
        self.attachments.clone()
    }

    pub(crate) fn install_commands(&self, tasks: kxed_core::plugin::PluginTasks) {
        self.attachments.commands().install(tasks);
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
        let header = LcHeader::from_viewer(self.epoch, LcOp::Relay, &Viewer::anonymous());
        let Ok(metadata) = header.encode() else {
            return false;
        };
        self.mesh.tell(peer, metadata, payload).is_ok()
    }

    pub(crate) fn mesh(&self) -> &dyn LivecellMesh {
        self.mesh.as_ref()
    }

    pub(crate) fn owner_live(&self, owner: OwnerId) -> bool {
        self.mesh.live_owners().contains(&owner)
    }

    pub(crate) fn connection_ttl(&self) -> Duration {
        self.connection_ttl
    }

    pub(crate) fn inbound(&self) -> LivecellInbound {
        LivecellInbound::new(
            self.runtime.clone(),
            self.layout.clone(),
            self.stage(),
            self.metrics(),
            self.attachments.clone(),
            self.viewers.clone(),
        )
    }

    pub(crate) fn locate(&self, token: &str) -> Locality {
        self.placement.locate(token)
    }

    /// 跟随 runtime：`auto` 下 recovery 可能在运行期首次观察到集群成员时才打开。
    pub(crate) fn recovery_enabled(&self) -> bool {
        self.runtime.recovery_enabled()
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
        op: LcOp,
        viewer: &Viewer,
        payload: Bytes,
    ) -> Result<(LcReply, Bytes), ForwardFailure> {
        let sent = payload.clone();
        self.ask_socket(node, op, 0, viewer, payload)
            .await
            .map_err(|failure| failure.settle(op, &sent))
    }

    pub(crate) fn record_failure(&self, op: LcOp, failure: &ForwardFailure) {
        self.metrics
            .record_forward(wire_op_label(op), failure.outcome());
    }

    pub(crate) fn record_ok(&self, op: LcOp) {
        self.metrics
            .record_forward(wire_op_label(op), ForwardOutcome::Ok);
    }
}

fn session_key(channel: u64) -> String {
    format!("ws:{channel}")
}

pub(crate) fn wire_op_label(op: LcOp) -> ForwardOp {
    match op {
        LcOp::Render => ForwardOp::Render,
        LcOp::Message => ForwardOp::Message,
        LcOp::Connect => ForwardOp::Connect,
        LcOp::Detach => ForwardOp::Detach,
        LcOp::UploadAuth => ForwardOp::UploadAuth,
        LcOp::UploadCommit => ForwardOp::UploadCommit,
        LcOp::UploadRelease => ForwardOp::UploadRelease,
        LcOp::Notify => ForwardOp::Notify,
        LcOp::NotificationAction => ForwardOp::NotificationAction,
        // Relay 是 tell-only，正常不进 ask 计量；独立成行保证穷举映射不说谎。
        LcOp::Relay => ForwardOp::Relay,
        LcOp::Fetch { .. } => ForwardOp::Fetch,
    }
}
