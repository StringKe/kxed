use crate::run::Outcome;
use kxed::{App, AppErr, ConfigLoader, ConnCtx, Reject, RuntimeConfig, Tcp, Ws, WsFrame};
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

/// 客户端与服务端同进程，每条连接占两个描述符；macOS 默认软上限只有 256。
pub(super) fn raise_fd_limit(needed: u64) -> Result<(), String> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // getrlimit 只写入 limit。
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return Err(format!("getrlimit: {}", std::io::Error::last_os_error()));
    }
    if limit.rlim_cur >= needed {
        return Ok(());
    }
    if limit.rlim_max < needed {
        return Err(format!(
            "RLIMIT_NOFILE hard limit {} is below the {needed} descriptors this boundary needs",
            limit.rlim_max
        ));
    }
    let raised = libc::rlimit {
        rlim_cur: needed,
        rlim_max: limit.rlim_max,
    };
    // setrlimit 只读取 raised。
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } != 0 {
        return Err(format!(
            "raising RLIMIT_NOFILE to {needed} failed (kern.maxfilesperproc may be lower): {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

pub(super) fn reject_outcome(result: Result<(), Reject>) -> Result<Outcome, String> {
    match result {
        Ok(()) => Ok(Outcome::Accepted),
        Err(Reject::Busy) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("{other:?}")),
    }
}

/// 拒绝后让出执行权，否则同步 try_send 在 Busy 上自旋，writer 与读者得不到时间片。
pub(super) async fn yielded(outcome: Result<Outcome, String>) -> Result<Outcome, String> {
    if matches!(outcome, Ok(Outcome::Rejected)) {
        tokio::task::yield_now().await;
    }
    outcome
}

/// 客户端连接的首帧是 4 字节编号，handler 据此登记自己的 `ConnCtx`，驱动直接在服务端连接上调用公开 API。
#[derive(Clone, Default)]
pub(super) struct Registry(Arc<Mutex<HashMap<u32, ConnCtx>>>);

impl Registry {
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<u32, ConnCtx>> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn insert(&self, hello: &[u8], ctx: ConnCtx) {
        if let Ok(id) = <[u8; 4]>::try_from(hello) {
            self.slots().insert(u32::from_le_bytes(id), ctx);
        }
    }

    pub(super) async fn wait(&self, id: u32) -> Result<ConnCtx, String> {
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
        .on_tcp(move |mut tcp: Tcp, ctx: ConnCtx| {
            let registry = tcp_registry.clone();
            async move {
                if let Ok(Some(hello)) = tcp.recv().await {
                    registry.insert(&hello, ctx);
                }
                while let Ok(Some(_)) = tcp.recv().await {}
                Ok::<(), AppErr>(())
            }
        })
        .ws("/ws", move |mut ws: Ws, ctx: ConnCtx| {
            let registry = registry.clone();
            async move {
                if let Ok(Some(WsFrame::Binary(hello))) = ws.recv().await {
                    registry.insert(&hello, ctx);
                }
                while let Ok(Some(_)) = ws.recv().await {}
                Ok::<(), AppErr>(())
            }
        })
}
