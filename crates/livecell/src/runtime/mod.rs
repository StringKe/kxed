use crate::address::PageAddressing;
use crate::{ClientKind, ComponentBox, MountReason, NotificationRenderer, ServerMessage, Viewer};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

#[cfg(test)]
use crate::{
    ClientMessage, ComponentEvent, Effect, EventCtx, MountCtx, PROTOCOL_VERSION, PreEscaped,
    RenderCtx,
};

mod authorize;
mod budget;
mod cacheable;
mod capability;
mod configuration;
mod counters;
mod credentials;
mod delivery;
mod dispatch;
mod frames;
mod i18n;
mod legacy_assets;
mod lifecycle;
mod limits;
mod metrics_snapshot;
mod model;
mod mount;
mod mount_support;
mod navigation;
mod notification;
mod outbound;
mod page_cell;
mod page_render;
mod procedure_uses;
mod publish;
mod push_response;
mod realtime;
pub(crate) mod recovery;
mod relay;
mod remount;
mod remount_modals;
mod replay;
mod retired;
mod retiring;
mod routes;
mod session;
mod topics;
mod trace;
mod unwind;
mod upload;
mod viewer_scope;
pub use authorize::{
    AuthorizeReason, NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision,
};
pub use cacheable::DETACHED_PAGE;
pub use capability::{
    carry_region_patch_cap, current_client_region_patch_cap, with_region_patch_cap,
};
pub use delivery::EffectDelivery;
pub use dispatch::EncodedResponse;
pub(crate) use frames::FrameSink;
pub use limits::LivecellLimits;
pub use metrics_snapshot::LivecellMetricsSnapshot;
use model::navigation_target;
pub(crate) use model::opaque_token;
pub use model::{MountError, MountedPage, RuntimeError};
use page_cell::PageCell;
use page_render::{PatchHistoryRing, Snapshot, render_page};
pub use procedure_uses::{
    ProcedureUsage, is_recording_procedure_uses, probe_page_uses, record_procedure_use,
};
#[cfg(test)]
pub(crate) use publish::STREAM_INBOX;
pub use publish::{MAX_TOPIC_MESSAGE_BYTES, TopicMessage};
pub use relay::{ClusterRelay, RelayFrame, RelayTarget, SessionFuture, SessionRelay};
pub use remount::Remounted;
use routes::RouteRegistry;
use session::SessionTable;
pub use session::{ConnectOutcome, ConnectedPage, PushReplay, SessionPush};
pub use upload::{UploadCredentials, UploadReservation, UploadTokenKey};

type ComponentFactory = Arc<dyn Fn() -> ComponentBox + Send + Sync>;

#[derive(Clone)]
pub struct LivecellRuntime {
    inner: Arc<RuntimeInner>,
}

impl LivecellRuntime {
    pub(crate) fn page_component(&self, page: &str) -> Option<&'static str> {
        self.inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(page)
            .map(|cell| cell.component_name())
    }
}

struct RuntimeInner {
    config: LivecellLimits,
    /// 宿主在 start 期才拿得到的两个限额（recovery.max_store_bytes 与 forward.max_pending_uploads）：构造期的 LivecellLimits 承载不了它们。
    max_store_bytes: AtomicUsize,
    max_pending_uploads: AtomicUsize,
    accepting: AtomicBool,
    /// recovery 开关：关闭时不渲染 store 块与 restore 标记，死 page 保持 404，N=1 的 HTML 与响应不含恢复元数据。
    recovery: AtomicBool,
    recovery_keys: std::sync::OnceLock<Option<Arc<recovery::Keys>>>,
    viewer_scope_key: std::sync::OnceLock<[u8; blake3::KEY_LEN]>,
    /// page 与 session token 的归址策略；默认 LocalAddressing，宿主在集群转发开启时注入。
    addressing: Mutex<Arc<dyn PageAddressing>>,
    /// 宿主集群扇出回调；未注入时 push/realtime/broadcast 只做本地投递。
    cluster_relay: Mutex<Option<relay::ClusterRelay>>,
    /// 宿主注入的目标路径裁决；未注入时 navigate 与 remount 的目标不额外复核，与不装 authz 的单机部署行为一致。
    has_navigation_authorizer: AtomicBool,
    navigation_authorizer: Mutex<Option<Arc<dyn authorize::ErasedNavigationAuthorizer>>>,
    routes: Mutex<RouteRegistry>,
    pages: RwLock<HashMap<String, Arc<PageCell>>>,
    /// 已预留名额、尚未登记进 `pages` 的在途 mount 数；只在持 `pages` 写锁时递增，与 `pages.len()` 一并对照 `max_pages`。
    mounting: AtomicUsize,
    /// 已摘除、等待 `drop_component` 的组件，由周期 sweep 与 shutdown 执行。
    retiring: Mutex<Vec<retiring::Retiring>>,
    /// 命令结束后才摘除被替换页面的后台任务：shutdown 在窗口内等它们，窗口结束时取消。
    deferred_retirements: Mutex<tokio::task::JoinSet<()>>,
    counters: counters::RuntimeCounters,
    /// 与 pages 同步增删；加锁顺序固定为 pages -> topics。
    topics: Mutex<topics::TopicIndex>,
    sessions: RwLock<SessionTable>,
    pending_uploads: Mutex<upload::PendingUploads>,
    notification_renderer: Mutex<NotificationRenderer>,
    upload_handler: Mutex<Option<crate::UploadHandler>>,
    #[cfg(feature = "sdui")]
    rich_text: Mutex<Arc<crate::sdui::rich_text::Settings>>,
    upload_store_degraded: AtomicBool,
    i18n: std::sync::OnceLock<crate::i18n::I18nSetup>,
    locale_cookie: std::sync::OnceLock<String>,
    procedures: std::sync::OnceLock<Arc<dyn crate::ProcedureRunner>>,
    procedure_uses: Mutex<Vec<procedure_uses::ProcedureUse>>,
    assets: Mutex<crate::Assets>,
    has_retired: AtomicBool,
    retired: Mutex<replay::ReplayRing<replay::PageEvent, retired::RetiredEvent>>,
    /// 重挂产物的回放环：浏览器超时后会以同一 event_id 重放同一条 POST，不回放就每次净多建一个 page 并占住 max_pages_per_session。
    remounts: Mutex<replay::ReplayRing<replay::PageEvent, remount::RemountEcho>>,
    mount_capacity_reject_total: AtomicU64,
    capacity_warnings: crate::WarnWindow,
}

impl RuntimeInner {
    pub(super) fn is_recovery_enabled(&self) -> bool {
        self.recovery.load(Ordering::Acquire)
    }
}

struct PageState {
    connection: String,
    csrf: String,
    revision: u64,
    viewer: Viewer,
    session: String,
    /// mount 时协商出的语言，此后每次 render 都用它；导航沿用，重挂按请求重新协商。
    locale: crate::Locale,
    push_transport: Option<crate::PushTransport>,
    topics: Vec<String>,
    component: ComponentBox,
    /// 组件处理事件时经 `EventCtx::field_store` 共享同一份 store。
    field_store: std::sync::Arc<serde_json::Value>,
    /// `field_store` 当前的序列化字节数，写入前据此判定 `max_field_store_bytes`。
    store_bytes: usize,
    /// 跨渲染累积的敏感字段路径：只用本次渲染收集到的标记，未渲染分支的明文会回到快照里。
    sensitive: BTreeSet<String>,
    /// 最近一次渲染登记的集合：写入前据此在 `field_store` 里建立数组，组件经 `EventCtx::fields` 据此得到页面展示的取值。
    collections: std::sync::Arc<crate::store::rendered::RenderedCollections>,
    /// 键是 event_id。
    processed: replay::ReplayRing<String, ProcessedOutcome>,
    /// 已在持锁状态下摘除：排在锁后面的请求据此判定 page 已死，而不是在已 drop 的组件上继续执行。
    retired: bool,
    /// 本条命令待输出的告警，命令释放页锁后才写日志，慢日志端不拖住同页排队者。
    written_failure: Option<dispatch::WrittenFieldFailure>,
    /// 长字段的声明与已收到的分片。
    long: crate::store::LongFields,
    /// 浏览器画面可能与 `last_html` 不同，下次事件渲染必须整页同步：刚送达的字段又被服务端改写、字段送达后没有渲染整页，或局部更新绕过了整页渲染。这时增量 Diff 可能为空，浏览器会留着自己的旧画面。
    resync_page: bool,
    loads: publish::PageLoads,
    /// 本页隔离的 `kxed-view` 细粒度响应式运行时。
    reactive: crate::ScopedRuntime,
    /// 本页双缓冲 `BlockSnapshot` 竞技场，用于 `Effect::Patch` 增量 Diff。
    block_arena: crate::BlockArena,
    /// 本页已下发给浏览器的视图代次，任何跳快照的渲染均推进此代次以使旧快照基线失效。
    render_epoch: u64,
    /// `block_arena` 当前快照对应的 `render_epoch`；与 `render_epoch` 不等时禁止复用旧基线做 Diff。
    snapshot_epoch: Option<u64>,
    /// 会话级 Diff 复用缓冲区，避免每次 Diff 重新分配哈希表与 LIS 临时数组。
    diff_scratch: kxed_view::DiffScratch,
    /// 本页增量 Patch 单调递增序号。
    patch_seq: u32,
    /// 最近一次整页 `Effect::Morph` 发生时所处的 `patch_seq`；未跨过该屏障的重连必须完整对齐。
    last_morph_patch_seq: Option<u32>,
    /// 有界增量 Patch 历史环，用于 `Connect` 握手 `last_applied_seq` 断线补发。
    patch_history: PatchHistoryRing,
    /// 上一帧下发给浏览器的整页 HTML，用于未实现 `snapshot()` 的组件自动执行 O(N) 文本槽位 Diff。
    last_html: Option<String>,
    /// 当前客户端是否已通过能力头或 WS 握手帧声明支持 `RegionPatch`；默认 `false`，滚动升级遇到旧脚本时安全回退 `Effect::Morph`。
    supports_region_patch: bool,
    /// 当前页面首屏、重挂或先前事件中已加载过的 `BeforeAlpine` 脚本去 hash 键集合，用于旧客户端事件回执精确过滤。
    loaded_before_alpine_scripts: BTreeSet<String>,
}

impl PageState {
    fn ensure_live(&self) -> Result<(), RuntimeError> {
        if self.retired {
            return Err(RuntimeError::PageNotFound);
        }
        Ok(())
    }

    pub(super) fn advance_render_epoch(&mut self) -> u64 {
        self.render_epoch = self.render_epoch.wrapping_add(1);
        self.render_epoch
    }

    pub(super) fn has_valid_snapshot_baseline(&self) -> bool {
        self.snapshot_epoch == Some(self.render_epoch)
    }

    pub(super) fn invalidate_snapshot_baseline(&mut self) {
        self.block_arena = crate::BlockArena::new();
        self.snapshot_epoch = None;
    }

    pub(super) fn record_snapshot_baseline(&mut self, snapshot: crate::BlockSnapshot) {
        self.block_arena = crate::BlockArena::new();
        self.block_arena.push_current(snapshot);
        self.snapshot_epoch = Some(self.render_epoch);
    }
}

struct ProcessedOutcome {
    revision: u64,
    kind: ClientKind,
    target: String,
    payload: serde_json::Value,
    updates: Vec<crate::ComponentUpdate>,
    calls: Vec<crate::ComponentCall>,
    outcome: Arc<ServerMessage>,
}

/// 已摘除 page 的 WS connect 回执：回显客户端的 page 与 revision 以通过浏览器响应校验，下发 `RemountReason::Gone`。
pub(super) fn connect_remount_signal(message: &crate::ClientMessage) -> ServerMessage {
    ServerMessage {
        version: crate::PROTOCOL_VERSION,
        page: message.page.clone(),
        connection: None,
        csrf: None,
        event_id: Some(message.event_id.clone()),
        revision: message.revision,
        returns: Vec::new(),
        dispatches: Vec::new(),
        error: None,
        assets: Vec::new(),
        effects: vec![crate::Effect::Remount {
            reason: crate::RemountReason::Gone,
        }],
    }
}

#[cfg(test)]
mod tests;
