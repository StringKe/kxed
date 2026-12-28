use crate::run::{LoadFuture, Outcome, Overflow, Plan, Report, saturate};
use bytes::Bytes;
use kxed_runtime::fabric::{
    ConnId, CountingHandler, FabricHandle, NodeId, PresenceTable, Reject, Uid,
};
use kxed_runtime::presence::{ClientFrame, PresenceRuntime};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

/// Fabric 不导出这两个常量，数值取自 `docs/reference/LIMITS.md` 的全集群在线用户路由表；
/// 填表阶段写不满即报 setup 失败。
const PRESENCE_ROUTE_CAPACITY: usize = 262_144;
const PRESENCE_UID_BYTES: usize = 64 * 1024 * 1024;
const OWNERS: u64 = 32;
/// 16KiB uid 让 4096 条 route 恰好占满 64MiB，远低于单 owner 8192 条与表 262144 条，拒绝只能来自 uid 字节预算。
const WIDE_UID: usize = 16 * 1024;
const PLAN: Plan = Plan {
    concurrency: 16,
    p99_limit: Duration::from_millis(50),
    overflow: Overflow::Rejects,
};

fn uid(serial: u64, len: usize) -> Uid {
    let mut bytes = vec![b'u'; len.max(8)];
    bytes[..8].copy_from_slice(&serial.to_le_bytes());
    Uid(Bytes::from(bytes))
}

fn put_outcome(result: Result<(), Reject>) -> Result<Outcome, String> {
    match result {
        Ok(()) => Ok(Outcome::Accepted),
        Err(Reject::Busy) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("presence put: {other:?}")),
    }
}

/// 每 4 次操作驱逐 1 条、写入 3 条新 uid：表始终顶在 262144 条上，新 route 只有在驱逐腾出的槽位里才被接纳。
struct Routes {
    table: PresenceTable,
    live: Mutex<VecDeque<(Uid, NodeId)>>,
    serial: AtomicU64,
}

impl Routes {
    fn put(&self) -> Result<Outcome, String> {
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        let (uid, node) = (uid(serial, 16), NodeId(u128::from(1 + serial % OWNERS)));
        let outcome = put_outcome(self.table.put(uid.clone(), node, 1, 1));
        if matches!(outcome, Ok(Outcome::Accepted)) {
            self.live
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .push_back((uid, node));
        }
        outcome
    }

    fn churn(&self, turn: u64) -> Result<Outcome, String> {
        let victim = turn
            .is_multiple_of(4)
            .then(|| {
                self.live
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .pop_front()
            })
            .flatten();
        match victim {
            Some((uid, node)) if self.table.evict(&uid, node, u64::MAX) => Ok(Outcome::Accepted),
            Some(_) => Err("a live presence route was already gone".into()),
            None => self.put(),
        }
    }
}

pub(in crate::drivers) async fn routes(window: Duration) -> Result<Report, String> {
    let routes = Arc::new(Routes {
        table: PresenceTable::new(),
        live: Mutex::new(VecDeque::with_capacity(PRESENCE_ROUTE_CAPACITY)),
        serial: AtomicU64::new(0),
    });
    for filled in 0..PRESENCE_ROUTE_CAPACITY {
        if !matches!(routes.put()?, Outcome::Accepted) {
            return Err(format!("presence table filled only {filled} routes"));
        }
    }
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let routes = routes.clone();
        move || -> LoadFuture {
            let outcome = routes.churn(turn.fetch_add(1, Ordering::Relaxed));
            Box::pin(std::future::ready(outcome))
        }
    };
    let probe = {
        let routes = routes.clone();
        async move {
            for owner in 1..=OWNERS {
                routes.table.evict_node(NodeId(u128::from(owner)));
            }
            routes
                .live
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clear();
            if !routes.table.is_empty() || routes.table.uid_bytes() != 0 {
                return Err("evicting every owner left routes or uid bytes behind".into());
            }
            let fresh = uid(u64::MAX, 16);
            routes
                .table
                .put(fresh.clone(), NodeId(1), 1, 1)
                .map_err(|error| format!("{error:?}"))?;
            routes
                .table
                .get(&fresh)
                .map(drop)
                .ok_or_else(|| "the recovered route is missing".to_string())
        }
    };
    saturate(window, PLAN, load, probe).await
}

type Binding = (Uid, ConnId, mpsc::Receiver<ClientFrame>);

/// 真实 bind 路径：每 4 次操作解绑 1 个连接、绑定 3 个新 uid，进程 uid 字节预算持续顶在 64MiB。
struct Bindings {
    presence: Arc<PresenceRuntime>,
    live: Mutex<VecDeque<Binding>>,
    serial: AtomicU64,
}

impl Bindings {
    fn bind(&self) -> Result<Outcome, String> {
        let uid = uid(self.serial.fetch_add(1, Ordering::Relaxed), WIDE_UID);
        let id = self.presence.conns.alloc();
        let (sender, receiver) = mpsc::channel(1);
        let outcome = put_outcome(self.presence.bind_user(uid.clone(), id, sender));
        if matches!(outcome, Ok(Outcome::Accepted)) {
            self.live
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .push_back((uid, id, receiver));
        }
        outcome
    }

    fn churn(&self, turn: u64) -> Result<Outcome, String> {
        let victim = turn
            .is_multiple_of(4)
            .then(|| {
                self.live
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .pop_front()
            })
            .flatten();
        match victim {
            Some((uid, id, _receiver)) => self
                .presence
                .unbind_user(&uid, id)
                .map(|()| Outcome::Accepted)
                .map_err(|error| format!("presence unbind: {error:?}")),
            None => self.bind(),
        }
    }
}

pub(in crate::drivers) async fn uid_bytes(window: Duration) -> Result<Report, String> {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let report = match PresenceRuntime::new(fabric.clone()) {
        Ok(presence) => {
            let report = drive_bindings(window, presence.clone()).await;
            let shutdown = presence
                .shutdown()
                .await
                .map_err(|error| format!("presence shutdown: {error:?}"));
            report.and_then(|report| shutdown.map(|()| report))
        }
        Err(error) => Err(format!("presence start: {error:?}")),
    };
    fabric.shutdown().await;
    report
}

async fn drive_bindings(
    window: Duration,
    presence: Arc<PresenceRuntime>,
) -> Result<Report, String> {
    let bindings = Arc::new(Bindings {
        presence,
        live: Mutex::new(VecDeque::new()),
        serial: AtomicU64::new(0),
    });
    for _ in 0..PRESENCE_UID_BYTES / WIDE_UID {
        if !matches!(bindings.bind()?, Outcome::Accepted) {
            return Err("presence uid budget rejected a bind below 64MiB".into());
        }
    }
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let bindings = bindings.clone();
        move || -> LoadFuture {
            let outcome = bindings.churn(turn.fetch_add(1, Ordering::Relaxed));
            Box::pin(std::future::ready(outcome))
        }
    };
    let probe = unbound_and_served(bindings);
    saturate(window, PLAN, load, probe).await
}

async fn unbound_and_served(bindings: Arc<Bindings>) -> Result<(), String> {
    let presence = &bindings.presence;
    if presence.fabric.presence().admission_reject_total() == 0 {
        return Err("the uid byte budget never rejected a route".into());
    }
    let live: Vec<Binding> = bindings
        .live
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .drain(..)
        .collect();
    for (uid, id, _receiver) in live {
        presence
            .unbind_user(&uid, id)
            .map_err(|error| format!("presence unbind: {error:?}"))?;
    }
    if presence.fabric.presence().uid_bytes() != 0 {
        return Err("unbinding every uid did not return the uid byte budget".into());
    }
    let fresh = uid(u64::MAX, WIDE_UID);
    let id = presence.conns.alloc();
    let (sender, mut receiver) = mpsc::channel(1);
    presence
        .bind_user(fresh.clone(), id, sender)
        .map_err(|error| format!("recovery bind: {error:?}"))?;
    let frame = ClientFrame::Bytes(Bytes::from_static(b"recovery"));
    presence
        .deliver_local(&fresh, frame.clone())
        .map_err(|error| format!("recovery deliver: {error:?}"))?;
    match receiver.recv().await {
        Some(received) if received == frame => Ok(()),
        _ => Err("the recovered binding did not receive its frame".into()),
    }
}
