use crate::ask_table::{AckTable, AskTable, Settle};
use crate::budget::{Budgeted, ByteBudget, BytePermit};
use crate::codec::{
    decode_rest, encode, encode_wire, encoded_envelope_parts_len, Frame, WireFrame, MAX_FRAME_REST,
    MAX_REPLY_FRAME, WIRE_SEGMENTS,
};
use crate::inbound::{InboundLease, InboundTracker};
use crate::metrics::{InboundDrop, Metrics};
use crate::types::{
    is_control_ask_kind, is_credit_floor_kind, AckErr, AskErr, AskHandlerError, Envelope,
    EnvelopeParts, InboundMode, MailboxHandler, NodeCapabilities, NodeId, Reject, ReplyParts,
    ACK_BATCH_IDS, APP_INBOUND, BATCH_BYTES, BATCH_FRAMES, CREDIT_BATCH, CTRL_Q,
    HANDLER_PANIC_PAYLOAD, INITIAL_CREDIT, KIND_PLACEMENT_VIEW, PLACEMENT_PROBE_PAYLOAD,
    PROBE_CREDIT_RESERVE, REPLY_Q, SESSION_APP_BYTES,
};
use crate::TaskAdmissionGates;
use bytes::{Buf, Bytes, BytesMut};
use flume::{bounded, Receiver, Sender, TryRecvError, TrySendError};
use futures_util::{stream::FuturesUnordered, FutureExt, StreamExt};
use parking_lot::{Mutex, RwLock};
use std::collections::{hash_map::RandomState, HashMap, HashSet};
use std::future::Future;
use std::hash::BuildHasher;
use std::io::IoSlice;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::{AbortHandle, JoinHandle};

const CREDIT_FLUSH: Duration = Duration::from_millis(1);
/// 洪泛类应用帧不得触碰的信用地板，224/32 的划分。
const BULK_CREDIT_FLOOR: u32 = 32;
/// ask 帧不得触碰的信用地板，低于洪泛类地板：洪泛压满后 ask 仍有 16 条，ask 挂满后控制 tell 仍有 15 条。
const ASK_CREDIT_FLOOR: u32 = 16;
const HELLO_MAGIC: [u8; 4] = *b"KXED";
/// Hello 与其后全部帧的 wire 版本。wire 字节变化必须抬升它，`tests/wire_golden.rs` 钉住每个版本的指纹。
pub const HELLO_VERSION: u8 = 7;
/// Hello 定长部分；其后是 wire 形状表。
const HELLO_LEN: usize = 33;
pub(crate) type SessionFailureHook = Arc<dyn Fn(String) + Send + Sync>;
pub(crate) type SessionDepartureHook = Arc<dyn Fn(NodeId, u64) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerHello {
    pub node: NodeId,
    pub generation: u64,
    pub capabilities: NodeCapabilities,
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

pub struct Session {
    pub peer: NodeId,
    pub generation: u64,
    pub capabilities: NodeCapabilities,
    outbound_credit: AtomicU32,
    app_tx: Mutex<Option<Sender<Budgeted<WireFrame>>>>,
    reply_tx: Mutex<Option<Sender<QueuedReply>>>,
    ack_tx: Mutex<Option<Sender<QueuedAck>>>,
    cancel_tx: Mutex<Option<Sender<u128>>>,
    control_notify: Notify,
    credit_return: CreditReturn,
    pause_app: AtomicBool,
    peer_accepting: AtomicBool,
    /// 对端已在关闭前宣告离开，本机不必再把清理帧重试给它。
    peer_departed: AtomicBool,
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
    outbound_app_budget: ByteBudget,
    inbound_app_budget: ByteBudget,
    reply_slots: Arc<Semaphore>,
    /// 每 session 的 ask handler 并发上限，叠在全局 ASK_SLOTS 之上：
    /// 没有它，一个对端的慢 handler 就能占满全局池并卡住所有 session 的信用归还。
    ask_lanes: AskLanes,
    ask_tasks: crate::executor::AskExecutor,
    reply_budget: ByteBudget,
    aborted: AtomicBool,
    next_task: AtomicU64,
    tasks: Mutex<HashMap<u64, SessionTask>>,
    remote_asks: Arc<RemoteAskRegistry>,
    /// 两端 Hello 形状表都声明且形状不同的 id，升序；Fabric kind 命中时双向按 NoRoute 拒绝。
    shape_mismatch: Box<[u64]>,
}

pub(crate) struct AppPermit<'a> {
    session: &'a Session,
    bytes: Option<BytePermit>,
    restore_credit: bool,
}

/// 请求的 credit 随 Reply 或 Reject 留到 writer 取走：handler 结束就归还的话，
/// 对端取消后重发会让排队的 Reply 超出信用窗口，最终占满 Reply slot 拆掉 session。
struct QueuedReply {
    frame: WireFrame,
    _slot: OwnedSemaphorePermit,
    _bytes: BytePermit,
    _credit: CreditLease,
}

impl QueuedReply {
    fn release(self) -> WireFrame {
        self.frame
    }
}

/// 发送端的 ack 槽要等 AckBatch 才释放，信用先到就能再发一整窗，在途 ack 越过按 peer 份额。
/// 因此 ack 与 tell 共持信用：writer 取走 ack 的同一轮写出批次，下一轮才发 Credit。
struct QueuedAck {
    id: u128,
    _credit: CreditLease,
}

struct ReplyPermit {
    slot: OwnedSemaphorePermit,
    bytes: BytePermit,
}

impl Drop for AppPermit<'_> {
    fn drop(&mut self) {
        if self.restore_credit {
            self.session.outbound_credit.fetch_add(1, Ordering::Release);
        }
    }
}

struct SessionShutdownGuard<'a> {
    session: &'a Session,
    armed: bool,
}

impl Drop for SessionShutdownGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.session.abort();
        }
    }
}

mod ask;
mod ask_lanes;
mod close;
mod core;
mod credit;
mod dispatch;
mod hello;
mod presence;
mod read;
mod remote_cancel;
mod route;
mod shutdown;
mod task;
mod write;

pub(crate) use close::CloseReason;
pub use hello::confirm_admission;
#[cfg(test)]
pub(crate) use hello::{
    auth_transcript, decode_hello_with_magic, encode_hello_with_magic, HELLO_MAGIC_AUTH,
    HELLO_MAGIC_PLAIN,
};
pub(crate) use hello::{exchange_hello, hello_version_mismatch};
pub use presence::{PresenceEntry, PresenceTable};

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
use hello::{decode_hello, encode_hello};
#[cfg(test)]
use read::read_frame;
#[cfg(test)]
use write::{drain_cancels, write_vectored_all, WriteBatch};

#[cfg(test)]
mod tests;
