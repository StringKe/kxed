//! 固定 HTTP、TCP、UDP 端口上的启动回滚：plugin 在 `start` 或 `ready` 拒绝后端口随回滚释放，
//! 各连续三次之后同一组端口上的启动成功并照常服务。Transport 排在全部 custom plugin 之后启动，
//! 所以 `start` 拒绝时还没有绑定，`ready` 拒绝时三个端口都已绑定，两条路径都要覆盖。

use kxed::config::ConfigLoader;
use kxed::net::{Tcp, TcpService, Udp, UdpService};
use kxed::plugin::{Plugin, PluginResult, PluginRun};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use tokio::io::AsyncReadExt;

#[derive(Clone, Copy)]
struct Ports {
    http: u16,
    tcp: u16,
    udp: u16,
}

impl Ports {
    /// 探测空闲端口后立即释放，之后每次启动都绑定这同一组端口。
    fn free() -> Self {
        let http = std::net::TcpListener::bind("127.0.0.1:0").expect("HTTP probe");
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").expect("TCP probe");
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").expect("UDP probe");
        Self {
            http: http.local_addr().unwrap().port(),
            tcp: tcp.local_addr().unwrap().port(),
            udp: udp.local_addr().unwrap().port(),
        }
    }

    /// 三个端口此刻都被占用：再绑一次全部失败。
    fn all_held(self) -> bool {
        std::net::TcpListener::bind(("127.0.0.1", self.http)).is_err()
            && std::net::TcpListener::bind(("127.0.0.1", self.tcp)).is_err()
            && std::net::UdpSocket::bind(("127.0.0.1", self.udp)).is_err()
    }

    fn config(self) -> ConfigLoader {
        ConfigLoader::testing()
            .with_override("tasks.storage.url", "sqlite::memory:")
            .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
            .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
            .and_then(|loader| {
                loader.with_override("server.http.bind", format!("127.0.0.1:{}", self.http))
            })
            .and_then(|loader| {
                loader.with_override("server.tcp.bind", format!("127.0.0.1:{}", self.tcp))
            })
            .and_then(|loader| {
                loader.with_override("server.udp.bind", format!("127.0.0.1:{}", self.udp))
            })
            .expect("fixed port overrides")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Start,
    Ready,
}

/// 在指定阶段拒绝启动；在 `ready` 拒绝时先记下三个端口是否都已被本进程绑定。
struct Refuse {
    stage: Stage,
    ports: Ports,
    held: Arc<AtomicUsize>,
}

impl Plugin for Refuse {
    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        if self.stage == Stage::Start {
            return Err("start refused".into());
        }
        Ok(())
    }

    async fn ready(&mut self, _ctx: PluginRun) -> PluginResult {
        if self.ports.all_held() {
            self.held.fetch_add(1, SeqCst);
        }
        Err("ready refused".into())
    }
}

fn app(ports: Ports) -> App {
    App::new()
        .config(ports.config())
        .routes(|router| {
            router.get("/", || async { "up" });
        })
        .tcp("main", TcpService::new(tcp))
        .udp("main", UdpService::new(udp))
}

async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    socket.send_bytes(Bytes::from_static(b"up"))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn udp(packet: Udp) -> Result<(), AppErr> {
    packet.reply_bytes(packet.bytes().clone())?;
    Ok(())
}

async fn refused(ports: Ports, stage: Stage, held: &Arc<AtomicUsize>) {
    let refuse = Refuse {
        stage,
        ports,
        held: held.clone(),
    };
    let error = app(ports)
        .plugin(refuse)
        .start()
        .await
        .err()
        .expect("a refusing plugin must abort startup");
    let expected = match stage {
        Stage::Start => "start refused",
        Stage::Ready => "ready refused",
    };
    assert!(format!("{error:?}").contains(expected), "{error:?}");
}

async fn serves(ports: Ports) {
    let running = app(ports)
        .start()
        .await
        .expect("the rolled back ports must be free for the next start");
    let response = crate::support::http(
        format!("127.0.0.1:{}", ports.http).parse().unwrap(),
        "GET",
        "/",
        None,
    )
    .await;
    assert_eq!((response.status, response.body.as_str()), (200, "up"));

    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", ports.tcp))
        .await
        .expect("TCP connect");
    let frame = tokio::time::timeout(EVENT_LIMIT, async {
        let length = stream.read_u32_le().await.expect("TCP frame length") as usize;
        let mut frame = vec![0_u8; length];
        stream.read_exact(&mut frame).await.expect("TCP frame body");
        frame
    })
    .await
    .expect("TCP frame in time");
    assert_eq!(frame, b"up");

    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    client
        .send_to(b"ping", ("127.0.0.1", ports.udp))
        .await
        .unwrap();
    let mut datagram = [0_u8; 16];
    let (length, _) = tokio::time::timeout(EVENT_LIMIT, client.recv_from(&mut datagram))
        .await
        .expect("UDP reply in time")
        .expect("UDP reply");
    assert_eq!(&datagram[..length], b"ping");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_start_refusals_on_fixed_ports_leave_them_free() {
    let ports = Ports::free();
    let held = Arc::new(AtomicUsize::new(0));
    for _ in 0..3 {
        refused(ports, Stage::Start, &held).await;
    }
    serves(ports).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_ready_refusals_release_the_bound_fixed_ports() {
    let ports = Ports::free();
    let held = Arc::new(AtomicUsize::new(0));
    for _ in 0..3 {
        refused(ports, Stage::Ready, &held).await;
    }
    assert_eq!(
        held.load(SeqCst),
        3,
        "every refusal happened while the three listeners were bound"
    );
    serves(ports).await;
}
