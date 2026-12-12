//! 单元测试用的脚本化 mesh：存活集合由用例改写，tell 与 ask 逐条记下，ask 挂起到用例 `answer` 或被丢弃。
//! 用例据此观察 owner 回告与接入节点 Detach 这类只经 tell 离开进程的信号；另有记帧的浏览器 WS 与导航页面。

use super::{LivecellMesh, MeshAskError, MeshAskFuture, MeshReply, OwnerId, PinnedTag};
use crate::livecell::forward::LivecellForward;
use axum::extract::ws::{Message, Utf8Bytes};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{ConnectionSink, Reject, RequestContext, Uid, Ws};
use kxed_livecell::{
    ComponentEvent, EventCtx, Layout, LiveComponent, LiveResult, LivecellRuntime, MountCtx,
    MountedPage, RenderCtx, RenderSink, TopicMessage,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch, Notify};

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

    fn is_cluster_configured(&self) -> bool {
        true
    }

    fn is_cluster_observed(&self) -> bool {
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
        _ctx: &mut EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("probe");
    }
}

/// 挂好 `/probe` 页面的 runtime 与跑在脚本化 mesh 上的转发器，connection_idle_timeout 为 30s。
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
    )
}

pub(crate) fn connect_message(page: &MountedPage) -> Bytes {
    let connect = serde_json::json!({
        "version": 1, "kind": "connect", "event_id": "connect", "target": "connect", "revision": page.revision,
        "page": page.page, "connection": page.connection, "csrf": page.csrf,
    });
    Bytes::from(connect.to_string())
}

/// 记下写给浏览器的每一帧文本。
#[derive(Default)]
pub(crate) struct Browser {
    frames: Mutex<Vec<String>>,
    written: Notify,
}

impl Browser {
    fn push(&self, text: Utf8Bytes) -> Result<(), Reject> {
        self.frames.lock().unwrap().push(text.to_string());
        self.written.notify_one();
        Ok(())
    }

    pub(crate) fn len(&self) -> usize {
        self.frames.lock().unwrap().len()
    }

    /// 第 `index` 条写给浏览器的帧（从 0 计）。
    pub(crate) async fn frame(&self, index: usize) -> serde_json::Value {
        let wait = async {
            loop {
                let notified = self.written.notified();
                if let Some(text) = self.frames.lock().unwrap().get(index) {
                    return serde_json::from_str(text).unwrap();
                }
                notified.await;
            }
        };
        tokio::time::timeout(EVENT_LIMIT, wait)
            .await
            .unwrap_or_else(|_| panic!("no frame {index} in {:?}", self.frames.lock().unwrap()))
    }
}

impl ConnectionSink for Browser {
    fn request_context(&self) -> Option<&RequestContext> {
        None
    }
    fn send_bytes(&self, _: Bytes) -> Result<(), Reject> {
        Ok(())
    }
    fn send_text(&self, text: Utf8Bytes) -> Result<(), Reject> {
        self.push(text)
    }
    fn send_text_wait(&self, text: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        Box::pin(async move { self.push(text) })
    }
    fn bind(&self, _: Uid) -> Result<(), Reject> {
        Ok(())
    }
    fn unbind(&self) -> Result<(), Reject> {
        Ok(())
    }
    fn join(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }
    fn leave(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }
    fn close(&self) -> Result<(), Reject> {
        Ok(())
    }
    fn terminate(&self) {}
    fn is_terminated(&self) -> bool {
        false
    }
}

/// 浏览器一侧的 WS：返回的发送端是浏览器发来的帧，`stop` 的发送端存活期间连接保持。
pub(crate) fn browser_socket(
    stop: watch::Receiver<bool>,
) -> (Ws, Arc<Browser>, mpsc::UnboundedSender<Message>) {
    let browser = Arc::new(Browser::default());
    let (inbound, frames) = mpsc::unbounded_channel::<Message>();
    let stream = futures_util::stream::unfold(frames, |mut frames| async move {
        frames.recv().await.map(|frame| (Ok(frame), frames))
    });
    let (socket, pump) = Ws::with_read_pump(stream, browser.clone(), stop, None);
    tokio::spawn(pump);
    (socket, browser, inbound)
}

/// `/leaving` 上一条导航到 `/loaded` 的事件。
pub(crate) fn navigate_message(page: &MountedPage) -> serde_json::Value {
    serde_json::json!({
        "version": 1, "kind": "event", "event_id": "go", "target": "go", "revision": page.revision,
        "page": page.page, "connection": page.connection, "csrf": page.csrf,
        "payload": {}, "updates": [], "calls": [{"method": "go", "params": []}],
    })
}

/// `/loaded` 拿到 `load_async` 结果后渲染出的文本。
pub(crate) const LOADED_MARKER: &str = "loaded total=42";

/// 导航用例按顺序放行的时刻：原页面开始释放、加载完成、`info` 执行完、原页面释放结束。
#[derive(Default)]
pub(crate) struct NavigationWindow {
    leaving: Notify,
    leave: Notify,
    load: Notify,
    informed: Notify,
}

impl NavigationWindow {
    /// 登记 `/leaving`（事件导航到 `/loaded`）与 `/loaded`（mount 时登记一个 `load_async`）。
    pub(crate) fn register(runtime: &LivecellRuntime) -> Arc<Self> {
        let window = Arc::new(Self::default());
        let leaving = Arc::clone(&window);
        runtime
            .page("/leaving", move || Leaving(Arc::clone(&leaving)))
            .unwrap();
        let loaded = Arc::clone(&window);
        runtime
            .page("/loaded", move || Loaded {
                window: Arc::clone(&loaded),
                total: None,
            })
            .unwrap();
        window
    }

    /// 新页面已登记、原页面仍在释放时让加载完成并发布，随后放行原页面释放结束与命令回复。
    pub(crate) async fn load_before_leaving(&self) {
        self.leaving.notified().await;
        self.load.notify_one();
        self.informed.notified().await;
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
        self.leave.notify_one();
    }
}

struct Leaving(Arc<NavigationWindow>);

impl LiveComponent for Leaving {
    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        ctx.navigate("/loaded");
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("leaving");
    }

    async fn drop_component(&mut self) -> LiveResult {
        self.0.leaving.notify_one();
        self.0.leave.notified().await;
        Ok(())
    }
}

struct Loaded {
    window: Arc<NavigationWindow>,
    total: Option<String>,
}

impl LiveComponent for Loaded {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let window = Arc::clone(&self.window);
        ctx.load_async("total", async move {
            window.load.notified().await;
            "42".to_string()
        });
        Ok(())
    }

    async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.total = Some(message.decode::<String>()?);
        self.window.informed.notify_one();
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        match &self.total {
            Some(total) => sink.buf.push_escaped(&format!("loaded total={total}")),
            None => sink.buf.push_escaped("loading"),
        }
    }
}
