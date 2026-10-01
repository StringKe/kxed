pub use crate::parts::{EnvelopeParts, ReplyParts};
use bytes::Bytes;
use std::fmt;
use std::future::Future;
use std::pin::Pin;

mod credit_floor;
mod delivery;

#[doc(hidden)]
pub use credit_floor::is_credit_floor_kind;

pub const MAX_PAYLOAD: usize = 64 * 1024;
pub const MAX_METADATA: usize = 2 * 1024;
pub const APP_INBOUND: usize = 256;
pub(crate) const SESSION_APP_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const LOCAL_MAILBOX_ITEMS: usize = 4096;
pub(crate) const LOCAL_MAILBOX_BYTES: usize = 16 * 1024 * 1024;
pub const ASK_SLOTS: usize = 1024;
pub const ACK_SLOTS: usize = 1024;
/// 单个 peer 占用 ask 与 ack 槽位表的上限，等于信用窗口：守信用的对端不会触及，
/// 慢 owner 至少要有 4 个才能占满 1024 个槽位。
pub const PEER_ASK_SLOTS: usize = INITIAL_CREDIT as usize;
pub const PEER_ACK_SLOTS: usize = INITIAL_CREDIT as usize;
pub(crate) const FABRIC_TASK_SLOTS: usize = 1024;
pub(crate) const HANDSHAKE_SLOTS: usize = 256;
/// 每 session 的 ask handler 并发上限。31 个远端 peer × 24 = 744 < ASK_SLOTS，
/// 余下的额度留给本机 `Dest::Local` ask 与突发。
pub(crate) const SESSION_ASK_HANDLERS: usize = 24;
pub(crate) const SESSION_CONTROL_ASK_HANDLERS: usize = 4;
pub(crate) const TASK_FAILURE_MESSAGES: usize = 64;
pub(crate) const TASK_FAILURE_MESSAGE_BYTES: usize = 512;
pub const CTRL_Q: usize = 32;
/// 排队的 Reply 与 Reject 各持有一条请求 credit，守信用的对端占用的 slot 不会超过信用窗口；
/// 每条按最大 Reply 帧预留字节，容量越大每 session 的字节上界越高。
pub const REPLY_Q: usize = INITIAL_CREDIT as usize;
pub const INITIAL_CREDIT: u32 = 256;
/// 信用窗口里只有放置探针能用的条数，其余应用帧最多用 `INITIAL_CREDIT - PROBE_CREDIT_RESERVE`。
pub const PROBE_CREDIT_RESERVE: u32 = 1;
pub const CREDIT_BATCH: u32 = 32;
pub const ACK_BATCH_IDS: usize = 32;
pub const BATCH_FRAMES: usize = 32;
pub const BATCH_BYTES: usize = 64 * 1024;
pub const MAX_NODES: usize = 32;
pub const KIND_JOB_STEAL: u16 = 1;
pub const KIND_CRON_SEEN: u16 = 2;
pub const KIND_PRESENCE_PUT: u16 = 3;
pub const KIND_PRESENCE_EVICT: u16 = 4;
pub const KIND_EVENT: u16 = 5;
pub const KIND_BROADCAST: u16 = 6;
pub const KIND_CONNECTION_PUSH: u16 = 7;
pub const KIND_PRESENCE_SYNC: u16 = 8;
pub const KIND_BROADCAST_EVENT: u16 = 9;
pub const KIND_CONNECTION_EVENT: u16 = 10;
pub const KIND_JOB_DELAY_SCHEDULE: u16 = 11;
pub const KIND_JOB_DELAY_CANCEL: u16 = 12;
pub const KIND_TASK_ROOT_ADMIT: u16 = 13;
pub const KIND_TASK_CHILD_ADMIT: u16 = 14;
pub const KIND_TASK_EXECUTE: u16 = 15;
pub const KIND_TASK_SETTLE: u16 = 16;
pub const KIND_TASK_CANCEL: u16 = 17;
pub const KIND_TASK_STATUS: u16 = 18;
pub const KIND_TASK_RESULT: u16 = 19;
pub const KIND_TASK_TIMER_HANDOFF: u16 = 20;
pub const KIND_TASK_CRON_ADMIT: u16 = 21;
pub const KIND_TASK_CRON_CANCEL: u16 = 22;
pub const KIND_TASK_CRON_LOOKUP: u16 = 23;
pub const KIND_TASK_CRON_OCCURRENCES: u16 = 24;
pub const KIND_TASK_CRON_SEEN_HANDOFF: u16 = 25;
pub const KIND_RESIDENT_CALL: u16 = 26;
pub const KIND_RESIDENT_NOTIFY: u16 = 27;
pub const KIND_RESIDENT_RELEASE: u16 = 28;
/// plugin 拥有的会话流量。Fabric 只保证三条通用属性，不认识任何 plugin 的报文语义：
/// 承载它的进程必须具备 `PUBLIC_CONNECTIONS`；drain 期间继续放行以服务既有会话，
/// 新建由业务层自己拒；路由头允许走独立的 metadata 段。
pub const KIND_PLUGIN_SESSION: u16 = 29;
/// 放置视图指纹的定向推送：mesh 每 tick 在 TCP session 上把本机 digest 推给每个 peer，
/// 让 agreement 只数「一个 TTL 内经 TCP 证实过」的对端，而不是 gossip 缓存副本。
pub const KIND_PLACEMENT_VIEW: u16 = 30;
pub(crate) const PLACEMENT_PROBE_PAYLOAD: usize = 24;
/// 30 已被 KIND_PLACEMENT_VIEW 占用，KIND_RESERVED 之前不再有空位；
/// 下一个需要 wire kind 的能力要么复用某个已有 kind 的 op 判别式，要么提升 KIND_RESERVED（wire 不兼容改动）。
pub const KIND_RESERVED: u16 = 31;
#[doc(hidden)]
pub const HANDLER_PANIC_PAYLOAD: &[u8] = b"handler panic";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u128);

impl NodeId {
    /// wire 与 gossip 上的 node 标识固定是 32 位小写十六进制大端表示。
    pub fn hex(self) -> String {
        const_hex::encode(self.0.to_be_bytes())
    }

    /// `const_hex` 会剥掉 `0x` 前缀，长度前置校验把它挡在外面：node 标识在 wire、
    /// gossip 和配置里只有裸 32 位一种写法。
    pub fn from_hex(s: &str) -> Option<Self> {
        (s.len() == 32)
            .then(|| const_hex::decode_to_array::<_, 16>(s).ok())
            .flatten()
            .map(|bytes| NodeId(u128::from_be_bytes(bytes)))
    }

    pub fn to_le_bytes(self) -> [u8; 16] {
        self.0.to_le_bytes()
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.hex())
    }
}

/// `Uid` 与 `Reject` 由 kxed-core 拥有，Fabric 与 handler 共用同一个定义，
/// 使 handler 错误映射不必反向依赖 Fabric。
pub use kxed_core::{Reject, Uid};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TopicId(pub Bytes);

impl TopicId {
    pub fn as_str(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dest {
    Local,
    Node(NodeId),
    User(Uid),
    Topic(TopicId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskHandlerError {
    Handler(Bytes),
    TooLarge,
}

impl From<Bytes> for AskHandlerError {
    fn from(value: Bytes) -> Self {
        Self::Handler(value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskErr {
    Busy,
    Overloaded,
    Timeout,
    /// 发送前就没有可用 session：请求从未离开本机，重发是安全的。
    PeerDead,
    /// 发送前本机已关闭或本地 handler 池已关闭：请求从未到达 handler。
    Closed,
    NoRoute,
    /// 请求或应答超限；应答超限时 handler 已执行，不能据此自动重发。
    TooLarge,
    Handler(Bytes),
    /// 请求已交给传输层，session 或本机在应答到达前关闭：对端 handler 可能已经
    /// 执行，调用方不能当作「未送达」重发，只能按业务的幂等性自行决定。
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AckErr {
    Busy,
    Overloaded,
    Timeout,
    PeerDead,
    Closed,
    NoRoute,
    TooLarge,
    /// 与 [`AskErr::Interrupted`] 同义：帧已交给传输层，ack 到达前 session 关闭。
    Interrupted,
}

impl From<Reject> for AskErr {
    fn from(r: Reject) -> Self {
        match r {
            Reject::Busy => AskErr::Busy,
            Reject::Closed => AskErr::Closed,
            Reject::PeerDead => AskErr::PeerDead,
            Reject::NoRoute => AskErr::NoRoute,
            Reject::TooLarge => AskErr::TooLarge,
            // Fabric 自身不产生 Encode；admit 误返回时与跨节点 wire 归一化同为 Closed。
            Reject::Encode => AskErr::Closed,
        }
    }
}

impl From<Reject> for AckErr {
    fn from(r: Reject) -> Self {
        match r {
            Reject::Busy => AckErr::Busy,
            Reject::Closed => AckErr::Closed,
            Reject::PeerDead => AckErr::PeerDead,
            Reject::NoRoute => AckErr::NoRoute,
            Reject::TooLarge => AckErr::TooLarge,
            Reject::Encode => AckErr::Closed,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Envelope {
    pub id: u128,
    pub corr: u128,
    pub kind: u16,
    pub dest: Dest,
    pub payload: Bytes,
    pub want_ack: bool,
    #[doc(hidden)]
    pub source: Option<NodeId>,
    #[doc(hidden)]
    pub source_generation: Option<u64>,
    #[doc(hidden)]
    pub route_applied: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboundMode {
    LocalTell,
    LocalAsk,
    RemoteTell,
    RemoteAsk,
}

impl InboundMode {
    pub const fn is_ask(self) -> bool {
        matches!(self, Self::LocalAsk | Self::RemoteAsk)
    }

    pub const fn is_remote(self) -> bool {
        matches!(self, Self::RemoteTell | Self::RemoteAsk)
    }
}

pub trait MailboxHandler: Send + Sync + 'static {
    fn admit(&self, _mode: InboundMode, _env: &Envelope) -> Result<(), Reject> {
        Ok(())
    }

    #[doc(hidden)]
    fn admit_envelope(&self, mode: InboundMode, env: &mut Envelope) -> Result<(), Reject> {
        self.admit(mode, env)
    }

    #[doc(hidden)]
    fn admit_parts(&self, mode: InboundMode, parts: &EnvelopeParts) -> Result<(), Reject> {
        if !parts.metadata().is_empty() {
            return Err(Reject::NoRoute);
        }
        self.admit(mode, parts.envelope())
    }

    #[doc(hidden)]
    fn admit_envelope_parts(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        if !parts.metadata().is_empty() {
            return Err(Reject::NoRoute);
        }
        self.admit_envelope(mode, parts.envelope_mut())
    }

    fn on_tell(&self, env: Envelope);

    fn route_tell(&self, env: Envelope) -> Result<(), Reject> {
        self.on_tell(env);
        Ok(())
    }

    #[doc(hidden)]
    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        if !parts.metadata().is_empty() {
            return Err(Reject::NoRoute);
        }
        self.route_tell(parts.into_envelope())
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

    #[doc(hidden)]
    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        if !parts.metadata().is_empty() {
            return Box::pin(async { Err(AskHandlerError::TooLarge) });
        }
        let future = self.on_ask(parts.into_envelope());
        Box::pin(async move { future.await.and_then(ReplyParts::plain) })
    }
}

#[doc(hidden)]
pub const fn is_task_transport_kind(kind: u16) -> bool {
    kind >= KIND_TASK_ROOT_ADMIT && kind <= KIND_TASK_CRON_SEEN_HANDOFF
}

/// Presence 的 Put/Evict/Sync 是集群状态同步而不是新工作：在 admission 关闭的
/// 进程上仍同步应用到路由表，退出中的进程才能收下对端的最终 Empty snapshot。
#[doc(hidden)]
pub const fn is_presence_control_kind(kind: u16) -> bool {
    matches!(
        kind,
        KIND_PRESENCE_PUT | KIND_PRESENCE_EVICT | KIND_PRESENCE_SYNC
    )
}

/// Resident 的调用、通知与 release 由 ResidentPlugin 在自己的 drain 里排空：业务 mailbox
/// drain 之后已激活实体仍要服务到 Resident drain，接管方的 release 询问也要在交接期间得到回答。
#[doc(hidden)]
pub const fn is_resident_kind(kind: u16) -> bool {
    matches!(
        kind,
        KIND_RESIDENT_CALL | KIND_RESIDENT_NOTIFY | KIND_RESIDENT_RELEASE
    )
}

/// 接管握手的 release 询问不排在业务 ask 之后：慢实体占满业务额度时，它仍要在 `release_timeout` 内得到回答。
pub(crate) const fn is_control_ask_kind(kind: u16) -> bool {
    kind == KIND_RESIDENT_RELEASE
}

/// 决定 metadata 分段是否允许附着在这个 kind 上。故意不拓宽
/// `is_task_transport_kind` 的 13..=25 区间——那段同时被 `kind_policy.rs` 用作
/// accepting 绕过闸门，拓宽会静默改变 26/27/28 的 admission 语义。
#[doc(hidden)]
pub const fn allows_metadata_kind(kind: u16) -> bool {
    is_task_transport_kind(kind) || kind == KIND_PLUGIN_SESSION
}

/// Tell 的 corr 只作为 Event 编码 tag 上线；发送端与解码端共用同一判定，否则对端按 BadControl 关闭 session。
pub(crate) const fn allows_tell_tag(kind: u16) -> bool {
    matches!(kind, KIND_BROADCAST_EVENT | KIND_CONNECTION_EVENT)
}

pub type NodeCapabilities = kxed_core::ProcessCapabilities;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnId(pub u64);
