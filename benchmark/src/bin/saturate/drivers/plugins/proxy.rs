use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const CONNECT_ATTEMPTS: u32 = 3;
const CONNECT_RETRY: Duration = Duration::from_millis(50);

/// 客户端到上游方向可暂停的回环 TCP 转发：暂停期间不读客户端字节，客户端 socket 发送缓冲写满后，
/// 写入方只能在自己的有界队列里排队，这是进程内让真实服务端「变慢」的唯一手段。
pub(super) struct PausableProxy {
    pub addr: std::net::SocketAddr,
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    upstream_error: Arc<Mutex<Option<String>>>,
    tasks: Vec<JoinHandle<()>>,
}

impl PausableProxy {
    pub async fn start(upstream: String) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|error| format!("proxy bind: {error}"))?;
        let addr = listener
            .local_addr()
            .map_err(|error| format!("proxy address: {error}"))?;
        let paused = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let upstream_error = Arc::new(Mutex::new(None));
        let accept = {
            let (paused, upstream_error) = (paused.clone(), upstream_error.clone());
            tokio::spawn(async move {
                while let Ok((client, _)) = listener.accept().await {
                    let (paused, upstream, upstream_error) =
                        (paused.clone(), upstream.clone(), upstream_error.clone());
                    tokio::spawn(async move {
                        match connect(&upstream).await {
                            Ok(server) => relay(client, server, paused).await,
                            Err(error) => {
                                upstream_error
                                    .lock()
                                    .unwrap_or_else(|poison| poison.into_inner())
                                    .get_or_insert(error);
                            }
                        }
                    });
                }
            })
        };
        Ok(Self {
            addr,
            paused,
            stopped,
            upstream_error,
            tasks: vec![accept],
        })
    }

    /// 首个连不上上游的原因；客户端只会看到连接被关，没有它就分不清端口转发故障与驱动缺陷。
    pub fn upstream_error(&self) -> Option<String> {
        self.upstream_error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// 以 `period` 为半周期交替暂停与放行，直到 `resume_for_good`。
    pub fn cycle(&mut self, period: Duration) {
        let (paused, stopped) = (self.paused.clone(), self.stopped.clone());
        self.tasks.push(tokio::spawn(async move {
            let mut tick = tokio::time::interval(period);
            while !stopped.load(Ordering::Relaxed) {
                tick.tick().await;
                let next = !paused.load(Ordering::Relaxed) && !stopped.load(Ordering::Relaxed);
                paused.store(next, Ordering::Relaxed);
            }
            paused.store(false, Ordering::Relaxed);
        }));
    }

    pub fn resume_for_good(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.paused.store(false, Ordering::Relaxed);
    }
}

impl Drop for PausableProxy {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// 一次并发建 256 条连接时，经端口转发的上游偶尔拒绝或超时，短暂重试后仍失败才算上游不可达。
async fn connect(upstream: &str) -> Result<TcpStream, String> {
    let mut last = String::new();
    for attempt in 0..CONNECT_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(CONNECT_RETRY).await;
        }
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(upstream)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) => last = format!("{upstream}: {error}"),
            Err(_) => last = format!("{upstream}: connect timed out after {CONNECT_TIMEOUT:?}"),
        }
    }
    Err(last)
}

async fn relay(client: TcpStream, server: TcpStream, paused: Arc<AtomicBool>) {
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);
    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = server.into_split();
    let upstream = async move {
        let mut chunk = vec![0_u8; 64 * 1024];
        loop {
            while paused.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            match client_read.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if server_write.write_all(&chunk[..read]).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = server_write.shutdown().await;
    };
    let downstream = async move {
        let _ = tokio::io::copy(&mut server_read, &mut client_write).await;
        let _ = client_write.shutdown().await;
    };
    tokio::join!(upstream, downstream);
}
