use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// 客户端到上游方向可暂停的回环 TCP 转发：暂停期间不读客户端字节，客户端 socket 发送缓冲写满后，
/// 写入方只能在自己的有界队列里排队，这是进程内让真实服务端「变慢」的唯一手段。
pub(super) struct PausableProxy {
    pub addr: std::net::SocketAddr,
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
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
        let accept = {
            let paused = paused.clone();
            tokio::spawn(async move {
                while let Ok((client, _)) = listener.accept().await {
                    let (paused, upstream) = (paused.clone(), upstream.clone());
                    tokio::spawn(async move {
                        if let Ok(server) = TcpStream::connect(&upstream).await {
                            relay(client, server, paused).await;
                        }
                    });
                }
            })
        };
        Ok(Self {
            addr,
            paused,
            stopped,
            tasks: vec![accept],
        })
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
