use crate::fabric::ask_table::{AckTable, AskTable};
use crate::fabric::budget::{Budgeted, LeaseBudget, LeasePermit};
use crate::fabric::codec::WireFrame;
use crate::fabric::inbound::InboundTracker;
use crate::fabric::metrics::Metrics;
use crate::fabric::types::{NodeId, ProcessCapabilities};
use crate::fabric::TaskAdmissionGates;
use acceptance::PeerAcceptance;
use credit::OutboundCredit;
use flume::Sender;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::{AbortHandle, JoinHandle};

const CREDIT_FLUSH: Duration = Duration::from_millis(1);
/// 洪泛类应用帧不得触碰的信用地板，224/32 的划分。
const BULK_CREDIT_FLOOR: u32 = 32;
/// ask 帧不得触碰的信用地板，低于洪泛类地板：洪泛压满后 ask 仍有 16 条，ask 挂满后控制 tell 仍有 15 条。
const ASK_CREDIT_FLOOR: u32 = 16;
/// 明文 preamble 的 magic；Noise 握手前就能识别非 Fabric 连接与版本不一致。
const HELLO_MAGIC: [u8; 4] = *b"KXEN";
/// preamble、握手、Hello、全部帧与 gossip 报文的 wire 版本。wire 字节变化必须抬升它，`tests/wire_golden/` 钉住每个版本的指纹。
pub const HELLO_VERSION: u8 = 18;
/// 加密通道内 Hello 的定长部分；其后是 wire 形状表。
const HELLO_LEN: usize = 28;
pub(crate) type SessionFailureHook = Arc<dyn Fn(String) + Send + Sync>;
pub(crate) type SessionDepartureHook = Arc<dyn Fn(NodeId, u64) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerHello {
    pub node: NodeId,
    pub generation: u64,
    pub capabilities: ProcessCapabilities,
    pub task_gates: TaskAdmissionGates,
}

struct SessionTask {
    abort: AbortHandle,
    monitor: Option<JoinHandle<()>>,
    abort_on_close: bool,
}

impl SessionTask {
    fn abort(&self) {
        self.abort.abort();
        if let Some(monitor) = &self.monitor {
            monitor.abort();
        }
    }

    async fn shutdown(mut self) {
        if self.abort_on_close {
            self.abort.abort();
        }
        if let Some(monitor) = self.monitor.as_mut() {
            let _ = monitor.await;
        }
    }

    async fn force_shutdown(mut self) {
        self.abort.abort();
        if let Some(monitor) = self.monitor.as_mut() {
            let _ = monitor.await;
        }
    }
}

impl Drop for SessionTask {
    fn drop(&mut self) {
        self.abort();
    }
}

pub struct PeerSession {
    pub peer: NodeId,
    pub generation: u64,
    pub capabilities: ProcessCapabilities,
    outbound_credit: OutboundCredit,
    app_tx: Mutex<Option<Sender<Budgeted<WireFrame>>>>,
    reply_tx: Mutex<Option<Sender<QueuedReply>>>,
    ack_tx: Mutex<Option<Sender<QueuedAck>>>,
    cancel_tx: Mutex<Option<Sender<u128>>>,
    control_notify: Notify,
    credit_return: CreditReturn,
    pause_app: AtomicBool,
    acceptance: PeerAcceptance,
    /// 本机待发的 Departing，由 writer 在退出前写出一次。
    departure_pending: AtomicBool,
    departure_done: Notify,
    departure_hook: OnceLock<SessionDepartureHook>,
    peer_task_gates: AtomicU8,
    closed: AtomicBool,
    route_token: OnceLock<u64>,
    close_notify: Notify,
    asks: Arc<AskTable>,
    acks: Arc<AckTable>,
    metrics: Arc<Metrics>,
    failure_hook: SessionFailureHook,
    accepting: Arc<dyn Fn(u16) -> bool + Send + Sync>,
    inbound: InboundTracker,
    outbound_app_budget: LeaseBudget,
    inbound_app_budget: LeaseBudget,
    reply_slots: Arc<Semaphore>,
    /// 每 session 的 ask handler 并发上限，叠在全局 ASK_SLOTS 之上：
    /// 没有它，一个对端的慢 handler 就能占满全局池并卡住所有 session 的信用归还。
    ask_lanes: AskLanes,
    ask_tasks: crate::fabric::executor::AskExecutor,
    reply_budget: LeaseBudget,
    aborted: AtomicBool,
    next_task: AtomicU64,
    tasks: Mutex<HashMap<u64, SessionTask>>,
    remote_asks: Arc<RemoteAskRegistry>,
    /// 两端 Hello 形状表有不同项；只进诊断，不参与选路与拒绝。
    shape_mismatch: bool,
}

/// 请求的 credit 随 Reply 或 Reject 留到 writer 取走：handler 结束就归还的话，对端取消后重发会让排队的 Reply 超出信用窗口，最终占满 Reply slot 拆掉 session。
struct QueuedReply {
    frame: WireFrame,
    _slot: OwnedSemaphorePermit,
    _bytes: LeasePermit,
    _credit: CreditLease,
}

impl QueuedReply {
    fn release(self) -> WireFrame {
        self.frame
    }
}

/// 发送端的 ack 槽要等 AckBatch 才释放，信用先到就能再发一整窗，在途 ack 越过按 peer 份额。
/// 因此 ack 与 tell 共持信用：writer 取出 ack 写出批次后，在随后的写出周期才释放 Credit。
struct QueuedAck {
    id: u128,
    _credit: CreditLease,
}

struct SessionShutdownGuard<'a> {
    session: &'a PeerSession,
    armed: bool,
}

impl Drop for SessionShutdownGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.session.abort();
        }
    }
}

mod acceptance;
mod ask;
mod ask_lanes;
mod close;
mod core;
mod credit;
mod dispatch;
mod hello;
mod permit;
mod presence;
mod read;
mod remote_cancel;
mod route;
mod secure;
mod shutdown;
mod task;
mod write;

pub(crate) use close::CloseReason;
pub(crate) use hello::{
    admission_refused_error, confirm_admission, exchange_hello, hello_version_mismatch,
    is_admission_refused,
};
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use hello::{decode_hello, encode_hello};
#[cfg(test)]
pub(crate) use permit::AppPermit;
use permit::ReplyPermit;
pub use presence::{PresenceEntry, PresenceTable};
pub(crate) use secure::SecureStream;
#[cfg(feature = "fuzz")]
pub(crate) use secure::{negotiate, respond_to, MAX_HANDSHAKE_MESSAGE};
#[cfg(test)]
pub(crate) use secure::{
    noise_pair, record_keys, secure_pair, RecordWriter, NOISE_PARAMS, PROLOGUE_CONTEXT,
};
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use secure::{
    preamble, record_key_pair, seal_records, RecordKey, RecordReader, MAX_RECORD_PLAIN,
    PREAMBLE_LEN,
};

use ask::{
    drop_oldest_inbound, execute_remote_ask, execute_remote_tell, reject_inbound, reject_panicked,
    spawn_control_ask, try_spawn_remote_ask,
};
use ask_lanes::AskLanes;
#[cfg(test)]
pub(crate) use ask_lanes::{SESSION_ASK_CLASS_HANDLERS, SESSION_ASK_HANDLERS};
use credit::{ask_charge, inbound_charge, outbound_charge, CreditLease, CreditReturn};
use dispatch::{consume_inbound, dispatch_direct, enqueue_inbound, kind_refusal};
use read::{reader, RemoteInbound};
use remote_cancel::{RemoteAskGuard, RemoteAskRegistration, RemoteAskRegistry};
use write::writer;

#[cfg(test)]
use write::{drain_cancels, WriteBatch};

#[cfg(test)]
mod tests;
