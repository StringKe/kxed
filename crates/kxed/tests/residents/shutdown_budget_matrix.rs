//! 停机预算矩阵：运行业务代码的收尾阶段逐个挂住以及同时挂住，Resident 的 `deactivate`
//! 仍拿到预算，停机总耗时仍在窗口内。各阶段的预算归属见 `docs/DESIGN.md` 第 19 节。

mod remote_caller;

use kxed::prelude::*;
use kxed::DeactivateReason;
use kxed::ResidentService;
use remote_caller::RemoteCaller;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// PluginManager 的 drain 与 shutdown 共用的绝对窗口。
const LIFECYCLE_WINDOW: Duration = Duration::from_secs(12);
/// 只挂住一个切片式阶段时，停机远短于窗口。
const SLICED_BOUND: Duration = Duration::from_secs(8);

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
    namespace = "kxed.tests.shutdown-budget-matrix",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
    version = 1,
)]
impl Resident for Ledger {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(Self(ctx.id().as_str().to_owned()))
    }

    async fn deactivate(&mut self, reason: DeactivateReason) {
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

#[kxed::task(mode = "normal", output = u32, error = String, max_input = 64, max_result = 128)]
struct Stuck;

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

async fn start(phases: &[Phase]) -> Running {
    let any = "127.0.0.1:0".parse().unwrap();
    let mut app = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind(any)
        .routes(|router| {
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
        app = app.udp("main", service.bind(any));
    }
    if phases.contains(&Phase::Tcp) {
        let service = TcpService::new(|_socket: Tcp| async move {
            enter(Phase::Tcp);
            std::future::pending::<Result<(), AppErr>>().await
        });
        app = app.tcp("main", service.bind(any));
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
async fn hang(running: &Running, phase: Phase) -> Option<Held> {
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
            let options = TaskOptions::default().with_max_result(128);
            let handle = running.app().submit(Stuck, options).await;
            drop(handle.expect("submit"));
            None
        }
        Phase::Event => {
            running.app().emit(Stall).expect("emit");
            None
        }
        Phase::Dispatch => {
            let started = || ENTERED[phase as usize].load(Ordering::Acquire) != before;
            Some(Held::Caller(remote_caller::hang(running, started).await))
        }
    };
    entered(phase, before).await;
    held
}

/// 返回停机耗时与错误文本；每个用例都要求 Resident 以 Shutdown 停用且没有阶段越过全局期限。
async fn shutdown_with(case: &str, phases: &[Phase]) -> (Duration, String) {
    let running = start(phases).await;
    let service = running
        .state::<ResidentService>()
        .expect("resident service");
    service
        .of::<Ledger>(ResidentId::new(case).unwrap())
        .call(Unit)
        .await
        .expect("activate the resident");
    let mut held = Vec::new();
    for &phase in phases {
        held.extend(hang(&running, phase).await);
    }

    let started = Instant::now();
    let shutdown = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, running.shutdown())
        .await
        .expect("shutdown returns");
    let elapsed = started.elapsed();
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
    (elapsed, message)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_endless_http_response_is_cut_at_the_transport_slice() {
    let (elapsed, message) = shutdown_with("http", &[Phase::Http]).await;
    assert!(elapsed < SLICED_BOUND, "HTTP drain waited {elapsed:?}");
    assert!(
        message.contains("HTTP connection drain slice elapsed; cancelled 1 open connection(s)"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_udp_handler_is_cut_at_the_transport_slice() {
    let (elapsed, message) = shutdown_with("udp", &[Phase::Udp]).await;
    assert!(elapsed < SLICED_BOUND, "UDP drain waited {elapsed:?}");
    assert!(
        message.contains("UDP handler drain slice elapsed"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_tcp_handler_is_dropped_by_the_shutdown_signal() {
    let (elapsed, _) = shutdown_with("tcp", &[Phase::Tcp]).await;
    assert!(elapsed < SLICED_BOUND, "TCP drain waited {elapsed:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_event_handler_is_cut_at_its_drain_slice() {
    let (elapsed, message) = shutdown_with("event", &[Phase::Event]).await;
    assert!(elapsed < SLICED_BOUND, "Event drain waited {elapsed:?}");
    assert!(
        message.contains("event handler drain slice elapsed"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_task_leaves_the_resident_reserve() {
    let (elapsed, message) = shutdown_with("task", &[Phase::Task]).await;
    assert!(elapsed < LIFECYCLE_WINDOW, "Task drain waited {elapsed:?}");
    assert!(message.contains("Task drain failed"), "{message}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_dispatch_whose_cancel_is_lost_leaves_the_resident_budget() {
    let (elapsed, _) = shutdown_with("dispatch", &[Phase::Dispatch]).await;
    assert!(
        elapsed < LIFECYCLE_WINDOW,
        "Mailbox drain waited {elapsed:?}"
    );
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
    let (elapsed, message) = shutdown_with("all", &phases).await;
    assert!(elapsed < LIFECYCLE_WINDOW, "shutdown took {elapsed:?}");
    for expected in [
        "HTTP connection drain slice elapsed",
        "UDP handler drain slice elapsed",
        "Task drain failed",
        "event handler drain slice elapsed",
    ] {
        assert!(message.contains(expected), "{expected}: {message}");
    }
}
