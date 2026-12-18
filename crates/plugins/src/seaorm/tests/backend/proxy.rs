use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// 夹在连接池与数据库之间的 TCP 代理。冻结时请求照常送达服务端，回包留在代理里，解冻后原样送出，等同于回复在网络上迟到；`sever` 断开当前全部连接，之后的新连接照常转发。
pub(super) struct Proxy {
    pub(super) url: String,
    hold: watch::Sender<Hold>,
    severed: watch::Sender<u64>,
    #[cfg(feature = "seaorm-mysql")]
    live: Arc<AtomicUsize>,
    accept: JoinHandle<()>,
}

/// `held` 是发出过标记语句的那条连接：只扣它的回包，其余连接照常转发。
#[derive(Clone, Copy, Default)]
struct Hold {
    frozen: bool,
    held: Option<usize>,
}

impl Proxy {
    pub(super) async fn start(url: &str) -> Self {
        Self::holding(url, None).await
    }

    /// 某条连接发出含 `marker` 的请求后，扣住这条连接之后的全部回包，直到 `thaw`。
    pub(super) async fn holding(url: &str, marker: Option<&'static [u8]>) -> Self {
        let (prefix, upstream, suffix) = split(url);
        let local = upstream
            .parse::<std::net::SocketAddr>()
            .is_ok_and(|addr| addr.ip().is_loopback());
        let mut proxy_suffix = suffix;
        if marker.is_some() && local && url.starts_with("mysql:") && !proxy_suffix.contains("ssl") {
            proxy_suffix.push(if proxy_suffix.contains('?') { '&' } else { '?' });
            proxy_suffix.push_str("ssl-mode=disabled");
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (hold, _) = watch::channel(Hold::default());
        let (severed, severed_rx) = watch::channel(0_u64);
        let live = Arc::new(AtomicUsize::new(0));
        let pipes = Pipes {
            hold: hold.clone(),
            severed: severed_rx,
            live: live.clone(),
            marker,
        };
        let accept = tokio::spawn(async move {
            for id in 0.. {
                let Ok((client, _)) = listener.accept().await else {
                    return;
                };
                let Ok(server) = TcpStream::connect(&upstream).await else {
                    continue;
                };
                tokio::spawn(pipes.clone().pipe(id, client, server));
            }
        });
        Self {
            url: format!("{prefix}127.0.0.1:{port}{proxy_suffix}"),
            hold,
            severed,
            #[cfg(feature = "seaorm-mysql")]
            live,
            accept,
        }
    }

    pub(super) fn freeze(&self) {
        self.hold.send_modify(|hold| hold.frozen = true);
    }

    pub(super) fn thaw(&self) {
        self.hold.send_replace(Hold::default());
    }

    pub(super) fn sever(&self) {
        self.severed.send_modify(|generation| *generation += 1);
    }

    /// 仍在转发的连接数；客户端关闭连接后对应的转发随即结束。
    #[cfg(feature = "seaorm-mysql")]
    pub(super) fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    #[cfg(feature = "seaorm-mysql")]
    pub(super) fn holds(&self) -> bool {
        self.hold.borrow().held.is_some()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.accept.abort();
        self.sever();
    }
}

/// 拆出 `scheme://user:pass@` 前缀、上游 `host:port` 与路径参数；没写端口时按 scheme 取默认端口。
fn split(url: &str) -> (String, String, String) {
    let scheme_end = url.find("://").expect("database URL must contain ://") + 3;
    let rest = &url[scheme_end..];
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host_start = authority.rfind('@').map_or(0, |at| at + 1);
    let host = &authority[host_start..];
    let upstream = if host.contains(':') {
        host.to_owned()
    } else if url.starts_with("mysql:") {
        format!("{host}:3306")
    } else {
        format!("{host}:5432")
    };
    let prefix = format!("{}{}", &url[..scheme_end], &authority[..host_start]);
    (prefix, upstream, rest[authority_end..].to_owned())
}

#[derive(Clone)]
struct Pipes {
    hold: watch::Sender<Hold>,
    severed: watch::Receiver<u64>,
    live: Arc<AtomicUsize>,
    marker: Option<&'static [u8]>,
}

struct Live(Arc<AtomicUsize>);

impl Drop for Live {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Pipes {
    async fn pipe(self, id: usize, mut client: TcpStream, mut server: TcpStream) {
        let Pipes {
            hold: holder,
            mut severed,
            live,
            marker,
        } = self;
        live.fetch_add(1, Ordering::SeqCst);
        let _live = Live(live);
        severed.mark_unchanged();
        let mut hold = holder.subscribe();
        let (mut from_client, mut to_client) = client.split();
        let (mut from_server, mut to_server) = server.split();
        let upload = async {
            let mut buffer = vec![0_u8; 16 * 1024];
            loop {
                let read = from_client.read(&mut buffer).await?;
                if read == 0 {
                    return Ok::<(), std::io::Error>(());
                }
                let chunk = &buffer[..read];
                if marker.is_some_and(|marker| contains(chunk, marker)) {
                    holder.send_modify(|hold| {
                        hold.held.get_or_insert(id);
                    });
                }
                to_server.write_all(chunk).await?;
            }
        };
        let download = async {
            let mut buffer = vec![0_u8; 16 * 1024];
            loop {
                let read = from_server.read(&mut buffer).await?;
                if read == 0 {
                    return Ok::<(), std::io::Error>(());
                }
                let _ = hold
                    .wait_for(|hold| !hold.frozen && hold.held != Some(id))
                    .await;
                to_client.write_all(&buffer[..read]).await?;
            }
        };
        tokio::select! {
            _ = upload => {}
            _ = download => {}
            _ = severed.changed() => {}
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}
