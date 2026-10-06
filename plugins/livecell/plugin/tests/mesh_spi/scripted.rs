//! SPI 的脚本化实现与探针。plugin 只认识 `LivecellMesh`，因此没有 Fabric 也没有
//! facade 时同样能跑完 build -> start -> shutdown，测试据此把「host 报告了什么」
//! 与「plugin 据此做了什么」逐条对上。

use bytes::Bytes;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun, PluginStop,
};
use kxed_core::Reject;
use kxed_plugin_livecell::mesh::{
    InstalledLivecellMesh, LivecellMesh, MeshAskError, MeshAskFuture, OwnerId, PinnedTag,
};
use kxed_plugin_livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    RenderContext,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// 注入进程的 incarnation 标签。它出现在 page token 前缀里，就证明铸造用的是
/// host 的答案而不是任何进程内默认值。
pub const PINNED_TAG: PinnedTag = [0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0xf6, 0x07, 0x18];

const LOCAL_OWNER: OwnerId = OwnerId::new(7);

/// `with_failing_peer` 加入成员视图的对端：它的 page 归属于此，ask 一律回登记的错误。
pub const PEER_TAG: PinnedTag = [0x5a; 8];
const PEER_OWNER: OwnerId = OwnerId::new(11);

pub struct ScriptedMesh {
    clustered: bool,
    observed: AtomicBool,
    public: bool,
    membership: watch::Sender<u64>,
    failing_peer: Option<MeshAskError>,
    members: Vec<OwnerId>,
}

impl ScriptedMesh {
    pub fn clustered() -> Self {
        Self {
            clustered: true,
            observed: AtomicBool::new(true),
            public: true,
            membership: watch::channel(1).0,
            failing_peer: None,
            members: Vec::new(),
        }
    }

    pub fn single_process() -> Self {
        Self {
            clustered: false,
            observed: AtomicBool::new(false),
            public: true,
            membership: watch::channel(1).0,
            failing_peer: None,
            members: Vec::new(),
        }
    }

    /// 加入一个存活成员：入站 Relay 只接受存活的非本机成员作为来源。
    pub fn with_member(mut self, owner: OwnerId) -> Self {
        self.members.push(owner);
        self
    }

    /// 启动配置没有声明集群的进程在运行期被别的进程当 seed 加入。
    pub fn observe_peer(&self) {
        self.observed.store(true, Ordering::Release);
        self.membership.send_modify(|version| *version += 1);
    }

    /// 测试保留一份句柄以便运行期改变 membership。
    pub fn shared(self) -> (Arc<Self>, InstalledLivecellMesh) {
        let mesh = Arc::new(self);
        (mesh.clone(), InstalledLivecellMesh::new(mesh))
    }

    pub fn with_failing_peer(mut self, error: MeshAskError) -> Self {
        self.failing_peer = Some(error);
        self
    }

    pub fn without_public_connections(mut self) -> Self {
        self.public = false;
        self
    }

    pub fn installed(self) -> InstalledLivecellMesh {
        InstalledLivecellMesh::new(Arc::new(self))
    }
}

impl LivecellMesh for ScriptedMesh {
    fn local_owner(&self) -> OwnerId {
        LOCAL_OWNER
    }

    fn local_pinned_tag(&self) -> PinnedTag {
        PINNED_TAG
    }

    fn live_owners(&self) -> Vec<OwnerId> {
        self.live_owner_tags()
            .into_iter()
            .map(|(_, owner)| owner)
            .collect()
    }

    fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)> {
        let mut tags = vec![(PINNED_TAG, LOCAL_OWNER)];
        if self.failing_peer.is_some() {
            tags.push((PEER_TAG, PEER_OWNER));
        }
        tags.extend(self.members.iter().map(|owner| ([0x3c; 8], *owner)));
        tags
    }

    fn subscribe_membership(&self) -> watch::Receiver<u64> {
        self.membership.subscribe()
    }

    fn cluster_configured(&self) -> bool {
        self.clustered
    }

    fn cluster_observed(&self) -> bool {
        self.observed.load(Ordering::Acquire)
    }

    fn accepts_public_connections(&self) -> bool {
        self.public
    }

    fn tell(&self, _target: OwnerId, _header: Bytes, _payload: Bytes) -> Result<(), Reject> {
        Err(Reject::NoRoute)
    }

    fn ask(
        &self,
        _target: OwnerId,
        _header: Bytes,
        _payload: Bytes,
        _timeout: Duration,
    ) -> MeshAskFuture {
        let error = self.failing_peer.unwrap_or(MeshAskError::NoRoute);
        Box::pin(async move { Err(error) })
    }
}

struct ProbePage;

impl LiveComponent for ProbePage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("mesh-spi-probe")
    }
}

pub fn plugin() -> LivecellPlugin {
    LivecellPlugin::new()
        .page("/probe", || ProbePage)
        .expect("register the probe page")
}

pub type Timeline = Arc<Mutex<Vec<&'static str>>>;

/// 只记录自己走到过哪个阶段的邻居 plugin。rollback 的证据是这条时间线，
/// 不是任何进程内部状态。
pub struct Neighbour(pub Timeline);

impl Plugin for Neighbour {
    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        self.0.lock().expect("timeline").push("neighbour.build");
        Ok(())
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        self.0.lock().expect("timeline").push("neighbour.start");
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.0.lock().expect("timeline").push("neighbour.shutdown");
        Ok(())
    }
}

/// 排在 Livecell 之后并在 start 期失败的 plugin：用来触发一次真实 rollback，
/// 让 Livecell 已经完成的 start 必须被回收。
pub struct FailAfterLivecell;

impl Plugin for FailAfterLivecell {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.after::<LivecellPlugin>();
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        Err("scripted start failure".into())
    }
}
