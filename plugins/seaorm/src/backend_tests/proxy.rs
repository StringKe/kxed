use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// 夹在连接池与数据库之间的 TCP 代理。冻结时请求照常送达服务端，回包留在代理里，解冻后原样送出，
/// 等同于回复在网络上迟到；`sever` 断开当前全部连接，之后的新连接照常转发。
pub(super) struct Proxy {
    pub(super) url: String,
    frozen: watch::Sender<bool>,
    severed: watch::Sender<u64>,
    accept: JoinHandle<()>,
}

impl Proxy {
    pub(super) async fn start(url: &str) -> Self {
        let (prefix, upstream, suffix) = split(url);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (frozen, frozen_rx) = watch::channel(false);
        let (severed, severed_rx) = watch::channel(0_u64);
        let accept = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let Ok(server) = TcpStream::connect(&upstream).await else {
                    continue;
                };
                tokio::spawn(pipe(client, server, frozen_rx.clone(), severed_rx.clone()));
            }
        });
        Self {
            url: format!("{prefix}127.0.0.1:{port}{suffix}"),
            frozen,
            severed,
            accept,
        }
    }

    pub(super) fn freeze(&self) {
        self.frozen.send_replace(true);
    }

    pub(super) fn thaw(&self) {
        self.frozen.send_replace(false);
    }

    pub(super) fn sever(&self) {
        self.severed.send_modify(|generation| *generation += 1);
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

async fn pipe(
    mut client: TcpStream,
    mut server: TcpStream,
    mut frozen: watch::Receiver<bool>,
    mut severed: watch::Receiver<u64>,
) {
    severed.mark_unchanged();
    let (mut from_client, mut to_client) = client.split();
    let (mut from_server, mut to_server) = server.split();
    let upload = tokio::io::copy(&mut from_client, &mut to_server);
    let download = async {
        let mut buffer = vec![0_u8; 16 * 1024];
        loop {
            let read = from_server.read(&mut buffer).await?;
            if read == 0 {
                return Ok::<(), std::io::Error>(());
            }
            let _ = frozen.wait_for(|frozen| !*frozen).await;
            to_client.write_all(&buffer[..read]).await?;
        }
    };
    tokio::select! {
        _ = upload => {}
        _ = download => {}
        _ = severed.changed() => {}
    }
}
