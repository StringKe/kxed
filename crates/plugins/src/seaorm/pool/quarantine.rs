use sea_orm::DbBackend;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TICKET_TTL: Duration = Duration::from_secs(10);
/// 允许 `PoolConnection::metadata()` 与进入 `after_release` 回调之间的微小调度偏差。
#[cfg_attr(
    not(any(
        feature = "seaorm-mysql",
        feature = "seaorm-postgres",
        feature = "seaorm-sqlite"
    )),
    allow(dead_code)
)]
const CLOCK_TOLERANCE: Duration = Duration::from_millis(2);

static MYSQL: ReleaseQuarantine = ReleaseQuarantine::new();
static POSTGRES: ReleaseQuarantine = ReleaseQuarantine::new();
static SQLITE: ReleaseQuarantine = ReleaseQuarantine::new();

#[derive(Clone, Copy, Debug)]
struct QuarantineTicket {
    #[cfg_attr(
        not(any(
            feature = "seaorm-mysql",
            feature = "seaorm-postgres",
            feature = "seaorm-sqlite"
        )),
        allow(dead_code)
    )]
    marked_at: Instant,
    expires_at: Instant,
}

/// 追踪超时取消或回滚失败后须在归还池时立即硬关闭的脏连接票据。
/// 正常干净归还不调用本结构，避免给热路径引入锁竞争。
pub(crate) struct ReleaseQuarantine {
    tickets: Mutex<Vec<QuarantineTicket>>,
}

impl ReleaseQuarantine {
    pub(crate) const fn new() -> Self {
        Self {
            tickets: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn mark(&self) {
        self.mark_at(Instant::now());
    }

    pub(crate) fn mark_at(&self, now: Instant) {
        let mut tickets = self.tickets.lock().unwrap_or_else(|e| e.into_inner());
        tickets.retain(|ticket| ticket.expires_at > now);
        tickets.push(QuarantineTicket {
            marked_at: now,
            expires_at: now + TICKET_TTL,
        });
    }

    /// 若存在早于等于该连接建连时刻之后登记的未过期隔离票据，则消费一条并返回 `true`。
    #[cfg_attr(
        not(any(
            feature = "seaorm-mysql",
            feature = "seaorm-postgres",
            feature = "seaorm-sqlite"
        )),
        allow(dead_code)
    )]
    pub(crate) fn take_if_predates(&self, age: Duration, now: Instant) -> bool {
        let mut tickets = self.tickets.lock().unwrap_or_else(|e| e.into_inner());
        tickets.retain(|ticket| ticket.expires_at > now);
        let created_at = now.checked_sub(age).unwrap_or(now);
        let Some(position) = tickets
            .iter()
            .position(|ticket| created_at <= ticket.marked_at + CLOCK_TOLERANCE)
        else {
            return false;
        };
        tickets.swap_remove(position);
        true
    }
}

pub(crate) fn mark_for_backend(backend: DbBackend) {
    match backend {
        DbBackend::MySql => MYSQL.mark(),
        DbBackend::Postgres => POSTGRES.mark(),
        DbBackend::Sqlite => SQLITE.mark(),
        _ => {}
    }
}

#[cfg(feature = "seaorm-mysql")]
pub(crate) fn mysql() -> &'static ReleaseQuarantine {
    &MYSQL
}

#[cfg(feature = "seaorm-postgres")]
pub(crate) fn postgres() -> &'static ReleaseQuarantine {
    &POSTGRES
}

#[cfg(feature = "seaorm-sqlite")]
pub(crate) fn sqlite() -> &'static ReleaseQuarantine {
    &SQLITE
}
