//! 本机到远程之间的 TCP 转发代理，模拟网络断开与恢复：关闭时新连接立即被丢弃、在途连接被切断，本机收到真实传输层连接错误而非远端 HTTP 状态码。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

pub struct Link {
    pub address: String,
    open: watch::Sender<bool>,
    attempts: Arc<AtomicU64>,
}

impl Link {
    /// `target` 是远程的 `http://host:port` 地址。
    pub async fn to(target: &str, open: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let upstream = target.trim_start_matches("http://").to_owned();
        let (gate, watcher) = watch::channel(open);
        let attempts = Arc::new(AtomicU64::new(0));
        let counted = attempts.clone();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                let mut gate = watcher.clone();
                let upstream = upstream.clone();
                tokio::spawn(async move {
                    if !*gate.borrow() {
                        return;
                    }
                    let Ok(mut server) = TcpStream::connect(&upstream).await else {
                        return;
                    };
                    tokio::select! {
                        _ = copy_bidirectional(&mut client, &mut server) => {}
                        () = async { let _ = gate.wait_for(|open| !*open).await; } => {}
                    }
                });
            }
        });
        Self {
            address,
            open: gate,
            attempts,
        }
    }

    /// 本机到这段链路上发起过的连接数，链路关闭时也计数。
    pub fn attempts(&self) -> u64 {
        self.attempts.load(Ordering::SeqCst)
    }

    pub fn set_open(&self, open: bool) {
        self.open.send_replace(open);
    }
}
