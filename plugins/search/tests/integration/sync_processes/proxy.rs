//! 可切断的 TCP 转发，模拟一个进程与一个服务之间的静默分区。切断期间新连接照常被本地接受但不连上游，
//! 已有连接两个方向都不再搬运字节、也不传递关闭，两端看到的都是链路无响应而不是拒绝或断开；
//! 恢复后积压的字节与关闭按原顺序送达，与分区短于 TCP 重传上限时的真实链路一致。

use std::io::ErrorKind;
use std::net::SocketAddr;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub struct Link {
    port: u16,
    cut: watch::Sender<bool>,
    accept: JoinHandle<()>,
}

impl Link {
    /// 转发到 `url` 的 authority（`host:port`，端口必填）。
    pub async fn open(url: &str) -> Self {
        let (start, end) = authority(url);
        let upstream = tokio::net::lookup_host(&url[start..end])
            .await
            .unwrap()
            .next()
            .unwrap_or_else(|| panic!("{} resolves to no address", &url[start..end]));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (cut, watch) = watch::channel(false);
        let accept = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                tokio::spawn(forward(client, upstream, watch.clone()));
            }
        });
        Self { port, cut, accept }
    }

    /// 把 `url` 的 authority 换成本转发的地址，用户名、密码、路径与参数不变。
    pub fn route(&self, url: &str) -> String {
        let (start, end) = authority(url);
        format!("{}127.0.0.1:{}{}", &url[..start], self.port, &url[end..])
    }

    pub fn partition(&self) {
        self.cut.send_replace(true);
    }

    pub fn heal(&self) {
        self.cut.send_replace(false);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

/// `scheme://user:password@host:port/path?query` 里 `host:port` 的字节区间；密码里的 `@` 已按 URL 规则转义。
fn authority(url: &str) -> (usize, usize) {
    let scheme = url.find("://").expect("url with a scheme") + 3;
    let end = url[scheme..]
        .find(['/', '?'])
        .map_or(url.len(), |offset| scheme + offset);
    let start = url[scheme..end]
        .rfind('@')
        .map_or(scheme, |at| scheme + at + 1);
    assert!(url[start..end].contains(':'), "{url} must name its port");
    (start, end)
}

async fn passable(cut: &mut watch::Receiver<bool>) {
    // 发送端随 Link 一起释放时用例已经结束，按畅通处理让残余连接自然收尾。
    let _ = cut.wait_for(|cut| !*cut).await;
}

async fn forward(client: TcpStream, upstream: SocketAddr, mut cut: watch::Receiver<bool>) {
    passable(&mut cut).await;
    let Ok(server) = TcpStream::connect(upstream).await else {
        return;
    };
    let (client_read, client_write) = client.into_split();
    let (server_read, server_write) = server.into_split();
    tokio::join!(
        pump(client_read, server_write, cut.clone()),
        pump(server_read, client_write, cut),
    );
}

/// 读到的字节在切断期间留在本端，恢复后再写出；读出错与对端关闭一样，经释放 `to` 向另一侧传递关闭。
async fn pump(from: OwnedReadHalf, to: OwnedWriteHalf, mut cut: watch::Receiver<bool>) {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        passable(&mut cut).await;
        let count = read(&from, &mut buffer).await;
        passable(&mut cut).await;
        if count == 0 || write_all(&to, &buffer[..count]).await.is_err() {
            return;
        }
    }
}

async fn read(from: &OwnedReadHalf, buffer: &mut [u8]) -> usize {
    loop {
        if from.readable().await.is_err() {
            return 0;
        }
        match from.try_read(buffer) {
            Ok(read) => return read,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(_) => return 0,
        }
    }
}

async fn write_all(to: &OwnedWriteHalf, mut bytes: &[u8]) -> std::io::Result<()> {
    while !bytes.is_empty() {
        to.writable().await?;
        match to.try_write(bytes) {
            Ok(written) => bytes = &bytes[written..],
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
