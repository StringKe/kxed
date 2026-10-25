use super::admission::{HTTP_OPERATIONS_CAPACITY, HTTP_PROBE_RESERVED_SLOTS};
use super::types::Runtime;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

#[derive(Clone, Copy)]
pub(crate) enum HttpListener {
    /// 只承载业务路由的端口：management 已分离的公网端口，或独立 WebSocket 端口。
    Business,
    /// 同时承载业务路由与 `/healthz`、`/readyz` 的公网端口。
    BusinessWithProbes,
    /// 独立 management 端口，请求容量是 operations semaphore。
    Operations,
}

/// 每个请求头（含 keep-alive 连接等待下一个请求的空闲期）必须在这段时间内读完。
pub(crate) const HTTP_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// 每条 HTTP/1 连接的读写缓冲上限；请求行加全部请求头超过它时返回 431 并关闭连接。
/// 取 hyper 首次扩容后的容量（8 KiB 的 2 倍），更大的值会被 BytesMut 扩容越过，上限不再精确。
pub(crate) const HTTP_CONNECTION_BUFFER_BYTES: usize = 16 * 1024;

/// request permit 从请求头解析完一直占到响应体写完，慢速发送 body、慢速读取响应的对端
/// 与卡住的 handler 都不能无限期持有它；四项来自 `server.http` 配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HttpTimeouts {
    pub(crate) body_idle: Duration,
    pub(crate) body_total: Duration,
    pub(crate) write_idle: Duration,
    pub(crate) handler: Duration,
}

impl HttpTimeouts {
    pub(crate) const DEFAULT: Self = Self {
        body_idle: Duration::from_secs(30),
        body_total: Duration::from_secs(300),
        write_idle: Duration::from_secs(60),
        handler: Duration::from_secs(30),
    };
}

/// 单个 HTTP listener 的连接边界。request permit 在请求头解析完才取，慢速发送请求头或
/// 空闲 keep-alive 的连接此前已经占住 fd、task 与读缓冲，只能按连接计数与读头时限约束。
#[derive(Clone)]
pub(crate) struct HttpConnectionLimit {
    slots: Arc<Semaphore>,
    probe_slots: Option<Arc<Semaphore>>,
    busy: Arc<AtomicU64>,
    header_read_timeout: Duration,
    write_idle_timeout: Duration,
}

/// `probe_only` 的连接来自探针预留名额，只能服务 `/healthz`、`/readyz` 且不保持 keep-alive。
pub(crate) struct HttpConnectionPermit {
    _permit: OwnedSemaphorePermit,
    probe_only: bool,
}

impl HttpConnectionPermit {
    pub(crate) fn probe_only(&self) -> bool {
        self.probe_only
    }
}

impl HttpConnectionLimit {
    pub(crate) fn new(
        capacity: usize,
        busy: Arc<AtomicU64>,
        header_read_timeout: Duration,
    ) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(capacity)),
            probe_slots: None,
            busy,
            header_read_timeout,
            write_idle_timeout: HttpTimeouts::DEFAULT.write_idle,
        }
    }

    pub(crate) fn with_write_idle_timeout(mut self, timeout: Duration) -> Self {
        self.write_idle_timeout = timeout;
        self
    }

    /// 探针与业务共用 listener 时，业务连接占满普通名额后探针仍要能进来，否则满载会被当成进程失活。
    pub(crate) fn with_probe_reserve(mut self, capacity: usize) -> Self {
        self.probe_slots = Some(Arc::new(Semaphore::new(capacity)));
        self
    }

    pub(crate) fn try_admit(&self) -> Option<HttpConnectionPermit> {
        if let Ok(permit) = self.slots.clone().try_acquire_owned() {
            return Some(HttpConnectionPermit {
                _permit: permit,
                probe_only: false,
            });
        }
        let reserved = self
            .probe_slots
            .as_ref()
            .and_then(|slots| slots.clone().try_acquire_owned().ok());
        match reserved {
            Some(permit) => Some(HttpConnectionPermit {
                _permit: permit,
                probe_only: true,
            }),
            None => {
                self.busy.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
    }

    /// 探针预留连接上被拒的业务请求与满载关闭的连接是同一种拒绝，计入同一个 busy 计数。
    pub(crate) fn busy_counter(&self) -> Arc<AtomicU64> {
        self.busy.clone()
    }

    pub(crate) fn header_read_timeout(&self) -> Duration {
        self.header_read_timeout
    }

    pub(crate) fn write_idle_timeout(&self) -> Duration {
        self.write_idle_timeout
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HttpConnectionDrain {
    Settled,
    /// HTTP 窗口内未收敛，取消时仍在的连接数与 `after_response` 任务数；全局 deadline 未受影响。
    Cancelled {
        connections: usize,
        after_response: usize,
    },
    /// 取消后的收敛也越过了全局 deadline，其余任务已被 abort。
    Expired,
}

impl Runtime {
    /// HTTP/1 每条连接同一时刻只有一个请求，连接上限取请求容量的 2 倍，余量留给 keep-alive 空闲连接。
    pub(crate) fn http_connection_limit(&self, listener: HttpListener) -> HttpConnectionLimit {
        let requests = match listener {
            HttpListener::Business | HttpListener::BusinessWithProbes => {
                self.limits.http_max_in_flight
            }
            HttpListener::Operations => HTTP_OPERATIONS_CAPACITY,
        };
        let limit = HttpConnectionLimit::new(
            requests.saturating_mul(2),
            self.connection_admission_rejects.http_busy.clone(),
            HTTP_HEADER_READ_TIMEOUT,
        )
        .with_write_idle_timeout(self.limits.http_timeouts.write_idle);
        match listener {
            HttpListener::BusinessWithProbes => limit.with_probe_reserve(HTTP_PROBE_RESERVED_SLOTS),
            HttpListener::Business | HttpListener::Operations => limit,
        }
    }

    /// 停机时 HTTP 连接的收口：permit、socket、handler 与 streaming body 都挂在连接 future 上，accept 循环退出后必须单独等它们释放。
    /// graceful 只等到 `window`：SSE 与 long-poll 可以无限期不结束，等到全局 `deadline` 会让后续实体 deactivate 拿不到预算。
    /// 取消后的收敛仍超过 `deadline` 时才调用 `on_cancel`，由调用方 abort 其余任务。
    pub(crate) async fn drain_http_connections(
        &self,
        window: Instant,
        deadline: Instant,
        on_cancel: impl FnOnce(),
    ) -> HttpConnectionDrain {
        self.http_connections.close();
        self.http_lingers.close();
        self.http_after_response.close();
        let window = window.min(deadline);
        if tokio::time::timeout_at(window.into(), self.settled_http_sockets())
            .await
            .is_ok()
        {
            return HttpConnectionDrain::Settled;
        }
        // 响应已送达的 lingering close 到点直接关闭，不算切片到期；超时判定与计数之间自然结束的连接同理。
        let connections = self.http_connections.len();
        let after_response = self.http_after_response.len();
        self.cancel_http_connections();
        // 取消只是让连接 future 在下一个 await 点返回，不等于此刻 socket 与 permit 已经归还。
        if tokio::time::timeout_at(deadline.into(), self.settled_http_sockets())
            .await
            .is_ok()
        {
            return match (connections, after_response) {
                (0, 0) => HttpConnectionDrain::Settled,
                _ => HttpConnectionDrain::Cancelled {
                    connections,
                    after_response,
                },
            };
        }
        on_cancel();
        self.settled_http_sockets().await;
        HttpConnectionDrain::Expired
    }

    /// 升级后的 IO 随 child task 结束才释放，它的 lingering close 晚于 HTTP drain 落进 tracker；
    /// child task drain 之后取消并等它们退出，停机返回前 socket 与 linger 名额一定已经归还。
    pub(crate) async fn release_upgraded_lingers(&self) {
        self.cancel_http_connections();
        self.http_lingers.wait().await;
    }

    /// 关闭的 tracker 一时为空 `wait` 就返回，连接 future 析构时仍会往 lingers 与 after_response spawn；
    /// 每轮之后按连接、lingers、after_response 的顺序重查，连接清空后才不会再有新任务落进另两个。
    async fn settled_http_sockets(&self) {
        let settled =
            |tracker: &tokio_util::task::TaskTracker| tracker.is_closed() && tracker.is_empty();
        while !(settled(&self.http_connections)
            && settled(&self.http_lingers)
            && settled(&self.http_after_response))
        {
            tokio::join!(
                self.http_connections.wait(),
                self.http_lingers.wait(),
                self.http_after_response.wait()
            );
        }
    }

    /// 取消等价于在同一个 await 点 drop 连接 future：socket 关闭，handler 与 body 一起释放。
    pub(crate) fn cancel_http_connections(&self) {
        self.http_connection_cancel.cancel();
        self.http_connections.close();
    }
}
