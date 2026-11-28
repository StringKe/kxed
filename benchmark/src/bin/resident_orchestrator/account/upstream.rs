//! 假的外部账号服务：只记录，不踢人。
//! 每条连接的 HELLO（实体、fence、pid）、每次心跳的到达时刻与关闭时刻都留在内存里，C1 的判定全部由这份记录给出，不依赖被测进程的自述。

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone, Debug)]
pub(super) struct Connection {
    pub fence: u64,
    pub pid: u32,
    pub hello: Instant,
    pub beats: Vec<Instant>,
    pub closed: Option<Instant>,
}

/// 同一实体前后两次激活之间的交接记录。
/// `stale_beats` 是新连接 HELLO 之后前任连接仍然发出的心跳数，非零即两个 owner 同时在外部系统上活跃；`overlap` 是前任连接在新连接 HELLO 之后还保持打开的时长。
#[derive(Debug)]
pub(super) struct Handoff {
    pub old: (u32, u64),
    pub new: (u32, u64),
    pub stale_beats: usize,
    pub overlap: Option<Duration>,
}

#[derive(Clone, Default)]
pub(super) struct Upstream {
    log: Arc<Mutex<Vec<(String, Connection)>>>,
}

impl Upstream {
    pub async fn start() -> Result<(Self, SocketAddr), String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|error| error.to_string())?;
        let addr = listener.local_addr().map_err(|error| error.to_string())?;
        let upstream = Self::default();
        let accepting = upstream.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(accepting.clone().serve(stream));
            }
        });
        Ok((upstream, addr))
    }

    async fn serve(self, stream: TcpStream) {
        let mut lines = BufReader::new(stream).lines();
        let Ok(Some(hello)) = lines.next_line().await else {
            return;
        };
        let mut parts = hello.split_whitespace().skip(1);
        let (Some(id), Some(fence), Some(pid)) = (parts.next(), parts.next(), parts.next()) else {
            return;
        };
        let (Ok(fence), Ok(pid)) = (fence.parse(), pid.parse()) else {
            return;
        };
        let index = {
            let mut log = self.lock();
            log.push((
                id.to_string(),
                Connection {
                    fence,
                    pid,
                    hello: Instant::now(),
                    beats: Vec::new(),
                    closed: None,
                },
            ));
            log.len() - 1
        };
        while let Ok(Some(_)) = lines.next_line().await {
            self.lock()[index].1.beats.push(Instant::now());
        }
        self.lock()[index].1.closed = Some(Instant::now());
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(String, Connection)>> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 按 HELLO 先后排列的连接。
    pub fn connections(&self, id: &str) -> Vec<Connection> {
        self.lock()
            .iter()
            .filter(|(entity, _)| entity == id)
            .map(|(_, connection)| connection.clone())
            .collect()
    }

    /// 相邻两次激活的交接。fence 必须严格递增，否则直接判失败。
    pub fn handoffs(&self, id: &str) -> Result<Vec<Handoff>, String> {
        let connections = self.connections(id);
        connections
            .windows(2)
            .map(|pair| {
                let (old, new) = (&pair[0], &pair[1]);
                if new.fence <= old.fence {
                    return Err(format!(
                        "fence did not increase across activations: {} then {}",
                        old.fence, new.fence
                    ));
                }
                Ok(Handoff {
                    old: (old.pid, old.fence),
                    new: (new.pid, new.fence),
                    stale_beats: old.beats.iter().filter(|beat| **beat > new.hello).count(),
                    overlap: old
                        .closed
                        .map(|closed| closed.saturating_duration_since(new.hello)),
                })
            })
            .collect()
    }
}
