//! 单元测试用的脚本化 mesh：存活集合由用例改写，tell 与 ask 逐条记下，ask 挂起到用例 `answer` 或被丢弃。
//! 用例据此观察 owner 回告与接入节点 Detach 这类只经 tell 离开进程的信号。

use super::{LivecellMesh, MeshAskError, MeshAskFuture, MeshReply, OwnerId, PinnedTag};
use crate::forward::LivecellForward;
use bytes::Bytes;
use kxed_core::Reject;
use kxed_livecell::{
    ComponentEvent, EventContext, Html, Layout, LiveComponent, LivecellRuntime, MountedPage,
    RenderContext,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{oneshot, watch, Notify};

/// (目标, 路由头, 载荷)
pub(crate) type Sent = (OwnerId, Bytes, Bytes);

pub(crate) struct ScriptedMesh {
    local: OwnerId,
    live: Mutex<Vec<OwnerId>>,
    tells: Mutex<Vec<Sent>>,
    asks: Mutex<Vec<Sent>>,
    pending: Mutex<VecDeque<oneshot::Sender<Result<MeshReply, MeshAskError>>>>,
    membership: watch::Sender<u64>,
    pub(crate) asked: Notify,
}

impl ScriptedMesh {
    pub(crate) fn new(local: OwnerId, live: Vec<OwnerId>) -> Arc<Self> {
        Arc::new(Self {
            local,
            live: Mutex::new(live),
            tells: Mutex::new(Vec::new()),
            asks: Mutex::new(Vec::new()),
            pending: Mutex::new(VecDeque::new()),
            membership: watch::channel(1).0,
            asked: Notify::new(),
        })
    }

    pub(crate) fn set_live(&self, live: Vec<OwnerId>) {
        *self.live.lock().unwrap() = live;
    }

    pub(crate) fn take_tells(&self) -> Vec<Sent> {
        std::mem::take(&mut *self.tells.lock().unwrap())
    }

    pub(crate) fn take_asks(&self) -> Vec<Sent> {
        std::mem::take(&mut *self.asks.lock().unwrap())
    }

    /// 按发出顺序给最早一个未应答的 ask 回话；从不应答的 ask 一直挂起。
    pub(crate) fn answer(&self, reply: Result<MeshReply, MeshAskError>) {
        let sender = self.pending.lock().unwrap().pop_front();
        let _ = sender.expect("an ask is waiting").send(reply);
    }
}

impl LivecellMesh for ScriptedMesh {
    fn local_owner(&self) -> OwnerId {
        self.local
    }

    fn local_pinned_tag(&self) -> PinnedTag {
        [7; 8]
    }

    fn live_owners(&self) -> Vec<OwnerId> {
        self.live.lock().unwrap().clone()
    }

    fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)> {
        vec![([7; 8], self.local)]
    }

    fn subscribe_membership(&self) -> watch::Receiver<u64> {
        self.membership.subscribe()
    }

    fn cluster_configured(&self) -> bool {
        true
    }

    fn cluster_observed(&self) -> bool {
        true
    }

    fn accepts_public_connections(&self) -> bool {
        true
    }

    fn tell(&self, target: OwnerId, header: Bytes, payload: Bytes) -> Result<(), Reject> {
        self.tells.lock().unwrap().push((target, header, payload));
        Ok(())
    }

    fn ask(
        &self,
        target: OwnerId,
        header: Bytes,
        payload: Bytes,
        _timeout: Duration,
    ) -> MeshAskFuture {
        self.asks.lock().unwrap().push((target, header, payload));
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().push_back(sender);
        self.asked.notify_one();
        Box::pin(async move {
            match receiver.await {
                Ok(reply) => reply,
                Err(_) => std::future::pending().await,
            }
        })
    }
}

pub(crate) struct ProbePage;

impl LiveComponent for ProbePage {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _context: &mut EventContext<'_>,
    ) -> kxed_livecell::LiveResult {
        Ok(())
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("probe")
    }
}

/// 挂好 `/probe` 页面的 runtime 与跑在脚本化 mesh 上的转发器，connection_ttl 为 30s。
pub(crate) fn forward_on(mesh: Arc<ScriptedMesh>) -> LivecellForward {
    let runtime = Arc::new(LivecellRuntime::default());
    runtime.page("/probe", || ProbePage).unwrap();
    LivecellForward::new(
        mesh,
        runtime,
        Layout::new(),
        Duration::from_secs(1),
        Duration::from_secs(1),
        4,
        1024 * 1024,
        8,
        32,
        Default::default(),
        8,
        8,
        Duration::from_secs(30),
        false,
    )
}

pub(crate) fn connect_message(page: &MountedPage) -> Bytes {
    let connect = serde_json::json!({
        "version": 1, "kind": "connect", "event_id": "connect", "target": "connect", "revision": page.revision,
        "page": page.page, "connection": page.connection, "csrf": page.csrf,
    });
    Bytes::from(connect.to_string())
}
