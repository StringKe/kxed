//! 长连接服务端复查的进程内合并：同一认证会话的多条连接按同一相位到点，
//! `SERVER_CHECK_JOIN_WINDOW` 内开始的复查共用一次存储读取，撤销滞后只多出这个窗口。

use kxed_core::Identity;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::OnceCell;
use tokio::time::Instant;

/// 只覆盖同一相位的连接在同一个 tick 上的调度抖动，远小于复查间隔，旧结果不会顶替下一个间隔的读取。
pub(crate) const SERVER_CHECK_JOIN_WINDOW: Duration = Duration::from_millis(50);

/// 低于这个条目数不清理：表的大小与活跃会话数同阶，清理成本摊到插入上。
const RETAIN_FLOOR: usize = 64;

#[derive(PartialEq, Eq, Hash)]
struct Key {
    session: Arc<str>,
    subject: Arc<str>,
    tenant: Option<Arc<str>>,
    scheme: Arc<str>,
}

impl Key {
    fn of(identity: &Identity) -> Option<Self> {
        Some(Self {
            session: identity.auth_session()?.into(),
            subject: identity.subject().into(),
            tenant: identity.tenant().map(Into::into),
            scheme: identity.scheme().into(),
        })
    }
}

struct Flight {
    started: Instant,
    outcome: OnceCell<Option<bool>>,
}

impl Flight {
    fn joinable(&self, now: Instant) -> bool {
        now.duration_since(self.started) < SERVER_CHECK_JOIN_WINDOW
    }
}

#[derive(Default)]
struct Flights {
    by_key: HashMap<Key, Arc<Flight>>,
    retain_at: usize,
}

#[derive(Default)]
pub(crate) struct ServerChecks {
    flights: Mutex<Flights>,
}

impl ServerChecks {
    /// `read` 只在没有可加入的复查时执行；领头的调用被取消时由下一个等待者接着读，其他连接不会空等。
    pub(crate) async fn check<F, Fut>(&self, identity: &Identity, read: F) -> Option<bool>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Option<bool>>,
    {
        let Some(key) = Key::of(identity) else {
            return read().await;
        };
        let flight = self.join(key);
        *flight.outcome.get_or_init(read).await
    }

    fn join(&self, key: Key) -> Arc<Flight> {
        let now = Instant::now();
        let mut flights = self
            .flights
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(flight) = flights
            .by_key
            .get(&key)
            .filter(|flight| flight.joinable(now))
        {
            return flight.clone();
        }
        let flight = Arc::new(Flight {
            started: now,
            outcome: OnceCell::new(),
        });
        flights.by_key.insert(key, flight.clone());
        if flights.by_key.len() >= flights.retain_at.max(RETAIN_FLOOR) {
            flights.by_key.retain(|_, flight| flight.joinable(now));
            flights.retain_at = flights.by_key.len() * 2;
        }
        flight
    }
}
