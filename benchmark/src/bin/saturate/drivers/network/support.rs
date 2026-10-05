use crate::run::Outcome;
use kxed::{
    App, AppErr, ConfigLoader, ConnectionSink, Reject, RuntimeConfig, Tcp, TcpService, Ws, WsFrame,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LOOPBACK_BINDS: [&str; 5] = [
    "fabric.cluster.bind",
    "fabric.gossip.bind",
    "server.http.bind",
    "server.tcp.bind",
    "server.udp.bind",
];
const REGISTRATION_LIMIT: Duration = Duration::from_secs(5);

pub(super) fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// 全部 listener 用 loopback 临时端口，Task 用内存 SQLite，驱动之间与本机其他进程互不冲突。
pub(super) fn runtime_config(overrides: &[(&str, &str)]) -> Result<RuntimeConfig, String> {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .map_err(text)?;
    for key in LOOPBACK_BINDS {
        loader = loader.with_override(key, "127.0.0.1:0").map_err(text)?;
    }
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).map_err(text)?;
    }
    RuntimeConfig::from_repository(loader.load().map_err(text)?).map_err(text)
}

pub(super) use kxed_bench::process::raise_fd_limit;

pub(super) fn reject_outcome(result: Result<(), Reject>) -> Result<Outcome, String> {
    match result {
        Ok(()) => Ok(Outcome::Accepted),
        Err(Reject::Busy) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("{other:?}")),
    }
}

/// 服务端一条连接的写入面（`Tcp::sink` / `Ws::sink`），驱动经它直接调用公开 API。
pub(super) type Conn = Arc<dyn ConnectionSink>;

/// 客户端连接的首帧是 4 字节编号，handler 据此登记自己的写入面。
#[derive(Clone, Default)]
pub(super) struct Registry(Arc<Mutex<HashMap<u32, Conn>>>);

impl Registry {
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<u32, Conn>> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn insert(&self, hello: &[u8], ctx: Conn) {
        if let Ok(id) = <[u8; 4]>::try_from(hello) {
            self.slots().insert(u32::from_le_bytes(id), ctx);
        }
    }

    pub(super) async fn wait(&self, id: u32) -> Result<Conn, String> {
        let started = Instant::now();
        loop {
            if let Some(ctx) = self.slots().get(&id).cloned() {
                return Ok(ctx);
            }
            if started.elapsed() > REGISTRATION_LIMIT {
                return Err(format!(
                    "connection {id} was not admitted within {REGISTRATION_LIMIT:?}"
                ));
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    pub(super) fn clear(&self) {
        self.slots().clear();
    }
}

/// 业务 TCP 与 `/ws` 都登记连接后只读不写；读错误即连接结束，不当作 handler 失败记日志。
pub(super) fn registry_app(registry: Registry) -> App {
    let tcp_registry = registry.clone();
    App::new()
        .tcp(
            "main",
            TcpService::new(move |mut tcp: Tcp| {
                let registry = tcp_registry.clone();
                async move {
                    if let Ok(Some(hello)) = tcp.recv().await {
                        registry.insert(&hello, tcp.sink());
                    }
                    while let Ok(Some(_)) = tcp.recv().await {}
                    Ok::<(), AppErr>(())
                }
            }),
        )
        .ws("/ws", move |mut ws: Ws| {
            let registry = registry.clone();
            async move {
                if let Ok(Some(WsFrame::Binary(hello))) = ws.recv().await {
                    registry.insert(&hello, ws.sink().clone());
                }
                while let Ok(Some(_)) = ws.recv().await {}
                Ok::<(), AppErr>(())
            }
        })
}
