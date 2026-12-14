//! 停机预算矩阵：运行业务代码的收尾阶段逐个挂住以及同时挂住，Resident 的 `deactivate`
//! 仍拿到预算，停机总耗时仍在窗口内。各阶段的预算归属见 `docs/DESIGN.md` 第 19 节。

mod remote_caller;

use kxed::app::Running;
use kxed::net::{Tcp, TcpService, Udp, UdpService};
use kxed::prelude::*;
use kxed::resident::{DeactivateReason, ResidentId, ResidentService};
use remote_caller::RemoteCaller;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

static ENTERED: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];
static DEACTIVATED: Mutex<Vec<(String, DeactivateReason)>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Http,
    Udp,
    Tcp,
    Task,
    Event,
    Dispatch,
}

/// 挂住的阶段持有的对端，必须活到停机结束。
enum Held {
    Connection(TcpStream),
    Caller(RemoteCaller),
}

fn enter(phase: Phase) {
    ENTERED[phase as usize].fetch_add(1, Ordering::Release);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit;

struct Ledger(String);

#[kxed::resident(
    name = "kxed.tests.shutdown-budget-matrix",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
)]
impl Resident for Ledger {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(Self(ctx.id().as_str().to_owned()))
    }

    async fn deactivate(&mut self, reason: DeactivateReason, _ctx: &ResidentCtx) {
        DEACTIVATED.lock().unwrap().push((self.0.clone(), reason));
    }
}

#[handles]
impl Handles<Unit> for Ledger {
    type Reply = Unit;

    async fn handle(&mut self, _: Unit, _: &ResidentCtx) -> Result<Unit, String> {
        Ok(Unit)
    }
}

#[derive(Serialize, Deserialize)]
struct Stuck;

#[kxed::task(max_input = 64, max_result = 128)]
impl NormalTask for Stuck {
    async fn run(self, _ctx: &TaskCtx) -> Result<u32, String> {
        enter(Phase::Task);
        std::future::pending().await
    }
}

#[event]
struct Stall;

#[on(Stall)]
async fn stall(_event: Stall) {
    enter(Phase::Event);
    std::future::pending::<()>().await
}

/// 先吐一个 chunk 让客户端确认响应已开始，之后永不结束（SSE、long-poll）。
fn endless_events() -> kxed::axum::body::Body {
    let first = futures_util::stream::once(async {
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"data: ready\n\n"))
    });
    kxed::axum::body::Body::from_stream(futures_util::StreamExt::chain(
        first,
        futures_util::stream::pending(),
    ))
}

async fn start(phases: &[Phase], remote: Option<&kxed_runtime::fabric::FabricHandle>) -> Running {
    let any = "127.0.0.1:0".parse().unwrap();
    let config = match remote {
        Some(remote) => {
            crate::support::clustered(vec![remote.gossip_advertise().unwrap().to_string()])
                .with_override("fabric.placement.expected_nodes", 2)
                .unwrap()
                .with_override("server.public.enabled", true)
                .unwrap()
                .with_override("fabric.allow_process_local", vec!["task_storage"])
                .unwrap()
        }
        None => crate::support::ephemeral(),
    };
    let mut app = App::new().config(config).http_bind(any).routes(|router| {
        router.get("/events", || async {
            enter(Phase::Http);
            endless_events()
        });
    });
    if phases.contains(&Phase::Udp) {
        let service = UdpService::new(|_packet: Udp| async move {
            enter(Phase::Udp);
            std::future::pending::<Result<(), AppErr>>().await
        });
        app = app.udp("main", service.with_bind_addr(any));
    }
    if phases.contains(&Phase::Tcp) {
        let service = TcpService::new(|_socket: Tcp| async move {
            enter(Phase::Tcp);
            std::future::pending::<Result<(), AppErr>>().await
        });
        app = app.tcp("main", service.with_bind_addr(any));
    }
    app.start().await.expect("start")
}

async fn entered(phase: Phase, before: usize) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while ENTERED[phase as usize].load(Ordering::Acquire) == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{phase:?} work never started"));
}

/// 让该阶段的业务代码开始运行并挂住。
async fn hang(
    running: &Running,
    phase: Phase,
    remote: &mut Option<kxed_runtime::fabric::FabricHandle>,
) -> Option<Held> {
    let before = ENTERED[phase as usize].load(Ordering::Acquire);
    let held = match phase {
        Phase::Http => {
            let addr = running.http;
            let mut client = TcpStream::connect(addr).await.expect("connect");
            let request = format!("GET /events HTTP/1.1\r\nHost: {addr}\r\n\r\n");
            client.write_all(request.as_bytes()).await.expect("request");
            tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
                let mut received = Vec::new();
                let mut chunk = [0_u8; 512];
                while !String::from_utf8_lossy(&received).contains("data: ready") {
                    let read = client.read(&mut chunk).await.expect("read");
                    assert!(read > 0, "the stream closed before its first event");
                    received.extend_from_slice(&chunk[..read]);
                }
            })
            .await
            .expect("first event");
            Some(Held::Connection(client))
        }
        Phase::Udp => {
            let target = running.udp_addr("main").expect("UDP listener");
            let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
            for _ in 0..250 {
                if ENTERED[phase as usize].load(Ordering::Acquire) != before {
                    break;
                }
                client.send_to(b"hold", target).await.expect("send");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            None
        }
        Phase::Tcp => Some(Held::Connection(
            TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
                .await
                .unwrap(),
        )),
        Phase::Task => {
            drop(running.submit(Stuck).await.expect("submit"));
            None
        }
        Phase::Event => {
            running.emit(Stall).await.expect("emit");
            None
        }
        Phase::Dispatch => {
            let started = || ENTERED[phase as usize].load(Ordering::Acquire) != before;
            Some(Held::Caller(
                remote_caller::hang(running, remote.take().expect("prepared caller"), started)
                    .await,
            ))
        }
    };
    entered(phase, before).await;
    held
}

/// 返回停机错误文本；每个用例都要求 Resident 以 Shutdown 停用且没有阶段越过全局期限。
/// 是否落在窗口内由 lifecycle 自己的超窗报错见证，不用本机计时：负载下的调度停顿会让墙钟耗时越过窗口而预算并未被吃掉。
async fn shutdown_with(case: &str, phases: &[Phase]) -> String {
    let mut remote = if phases.contains(&Phase::Dispatch) {
        Some(remote_caller::boot().await)
    } else {
        None
    };
    let running = start(phases, remote.as_ref()).await;
    if let Some(remote) = &remote {
        remote_caller::converge(&running, remote).await;
    }
    let service = running
        .state::<ResidentService>()
        .expect("resident service");
    service
        .resident::<Ledger>(ResidentId::new(case).unwrap())
        .call(Unit)
        .await
        .expect("activate the resident");
    let mut held = Vec::new();
    for &phase in phases {
        held.extend(hang(&running, phase, &mut remote).await);
    }

    let shutdown = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, running.shutdown())
        .await
        .expect("shutdown returns");
    let mut callers = Vec::new();
    for held in held {
        match held {
            Held::Connection(connection) => drop(connection),
            Held::Caller(caller) => callers.push(caller),
        }
    }

    let reasons: Vec<_> = DEACTIVATED
        .lock()
        .unwrap()
        .iter()
        .filter(|(id, _)| id == case)
        .map(|(_, reason)| *reason)
        .collect();
    assert_eq!(
        reasons,
        [DeactivateReason::Shutdown],
        "{case}: a stalled phase consumed the Resident drain budget; shutdown={shutdown:?}"
    );
    assert_eq!(service.active(), 0);
    let message = shutdown
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(
        !message.contains("exceeded the shutdown deadline"),
        "{case}: {message}"
    );
    assert!(!message.contains("resident drain"), "{case}: {message}");
    assert!(!message.contains("tasks exceeded"), "{case}: {message}");
    for caller in callers {
        caller.expect_cut_at_receiver_limit(case).await;
    }
    message
}

/// 切片式阶段的因果证据是切片到期的报错加上 `shutdown_with` 里 Resident 仍以 Shutdown 停用：挂住的阶段没有吃掉 Resident 的预算。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_endless_http_response_is_cut_at_the_transport_slice() {
    let message = shutdown_with("http", &[Phase::Http]).await;
    assert!(
        message.contains("HTTP connection drain slice elapsed; cancelled 1 open connection(s)"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_udp_handler_is_cut_at_the_transport_slice() {
    let message = shutdown_with("udp", &[Phase::Udp]).await;
    assert!(
        message.contains("UDP handler drain slice elapsed"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_tcp_handler_is_dropped_by_the_shutdown_signal() {
    shutdown_with("tcp", &[Phase::Tcp]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_event_handler_is_cut_at_its_drain_slice() {
    let message = shutdown_with("event", &[Phase::Event]).await;
    assert!(
        message.contains("event handler drain slice elapsed"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_task_leaves_the_resident_reserve() {
    let message = shutdown_with("task", &[Phase::Task]).await;
    assert!(
        message.is_empty(),
        "cleanly cancelled task drain should not fail shutdown: {message}"
    );
}

/// Mailbox drain 有上界的见证是接收侧按自己的 `dispatch.timeout` 截断那次 ask，见 `expect_cut_at_receiver_limit`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_dispatch_whose_cancel_is_lost_leaves_the_resident_budget() {
    shutdown_with("dispatch", &[Phase::Dispatch]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_phase_stalled_at_once_still_fits_the_window() {
    let phases = [
        Phase::Http,
        Phase::Udp,
        Phase::Tcp,
        Phase::Task,
        Phase::Event,
    ];
    let message = shutdown_with("all", &phases).await;
    for expected in [
        "HTTP connection drain slice elapsed",
        "UDP handler drain slice elapsed",
        "event handler drain slice elapsed",
    ] {
        assert!(message.contains(expected), "{expected}: {message}");
    }
}
