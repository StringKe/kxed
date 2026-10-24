//! `ctx.after_response`：响应写完后执行，5xx 不执行，每个请求至多 16 个，停机的 HTTP drain 等它结束。

use kxed::http::HttpDrainSignal;
use kxed::plugin::{Plugin, PluginResult, PluginStop};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

#[derive(Clone)]
struct Probe {
    started: Arc<AtomicBool>,
    ran: Arc<AtomicUsize>,
    dropped: Arc<AtomicBool>,
    gate: Arc<Semaphore>,
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            started: Arc::default(),
            ran: Arc::default(),
            dropped: Arc::default(),
            gate: Arc::new(Semaphore::new(0)),
        }
    }
}

/// 登记的 future 被丢弃而没有执行时置位。
struct DropMark(Arc<AtomicBool>);

impl Drop for DropMark {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Probe {
    fn gated(&self) -> impl Future<Output = Result<(), AppErr>> + Send + 'static {
        let probe = self.clone();
        let mark = DropMark(self.dropped.clone());
        async move {
            let _mark = mark;
            probe.started.store(true, Ordering::Release);
            let _permit = probe.gate.acquire().await.expect("gate");
            probe.ran.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }
    }

    fn counted(&self) -> impl Future<Output = Result<(), AppErr>> + Send + 'static {
        let probe = self.clone();
        let mark = DropMark(self.dropped.clone());
        async move {
            let _mark = mark;
            probe.ran.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }
    }

    /// 请求已结束：任务的 ctx 不能是已取消的请求 context，期限也不能是 handler 的期限，带期限的调用才能成功。
    async fn bounded(self, ctx: AppCtx, handler_deadline: Instant) -> Result<(), AppErr> {
        let deadline = ctx.deadline().expect("the work has a deadline");
        let cancelled = ctx
            .request_context()
            .and_then(|request| request.cancellation())
            .is_some_and(|token| token.is_cancelled());
        let call = tokio::time::timeout_at(deadline.into(), tokio::task::yield_now()).await;
        if deadline > handler_deadline && !cancelled && call.is_ok() {
            self.ran.fetch_add(1, Ordering::AcqRel);
        }
        Ok(())
    }

    fn ran(&self) -> usize {
        self.ran.load(Ordering::Acquire)
    }
}

fn app(probe: &Probe) -> App {
    let (gated, bounded, failed, missing, many) = (
        probe.clone(),
        probe.clone(),
        probe.clone(),
        probe.clone(),
        probe.clone(),
    );
    App::new()
        .config(crate::ephemeral::config())
        .routes(move |router| {
            router.get("/gated", move |ctx: AppCtx| {
                let work = gated.gated();
                async move {
                    ctx.after_response(move |_ctx| work)?;
                    Ok::<_, AppErr>("accepted")
                }
            });
            router.get("/bounded", move |ctx: AppCtx| {
                let probe = bounded.clone();
                async move {
                    let handler_deadline = ctx.deadline().expect("handler deadline");
                    ctx.after_response(move |ctx| probe.bounded(ctx, handler_deadline))?;
                    Ok::<_, AppErr>("bounded")
                }
            });
            router.get("/failed", move |ctx: AppCtx| {
                let work = failed.counted();
                async move {
                    ctx.after_response(move |_ctx| work)?;
                    Err::<&str, _>(AppErr::internal("the order could not be stored"))
                }
            });
            router.get("/missing", move |ctx: AppCtx| {
                let work = missing.counted();
                async move {
                    ctx.after_response(move |_ctx| work)?;
                    Err::<&str, _>(AppErr::not_found())
                }
            });
            router.get("/many", move |ctx: AppCtx| {
                let probe = many.clone();
                async move {
                    for _ in 0..16 {
                        let work = probe.counted();
                        ctx.after_response(move |_ctx| work)?;
                    }
                    let work = probe.counted();
                    let rejected = ctx.after_response(move |_ctx| work).expect_err("17th");
                    Ok::<_, AppErr>(rejected.code().unwrap_or_default().to_owned())
                }
            });
        })
}

async fn get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let response = client
        .get(format!("http://{addr}{path}"))
        .send()
        .await
        .expect("request");
    let status = response.status().as_u16();
    (status, response.text().await.expect("body"))
}

async fn until(what: &str, ready: impl Fn() -> bool) {
    let reached = tokio::time::timeout(EVENT_LIMIT, async {
        while !ready() {
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(reached.is_ok(), "{what} never happened");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_runs_once_the_response_is_sent() {
    let probe = Probe::default();
    let running = app(&probe).start().await.expect("start");
    let addr = running.http_addr();

    let answered = get(addr, "/gated").await;
    let ran_before_release = probe.ran();
    probe.gate.add_permits(1);
    until("the gated work", || probe.ran() == 1).await;
    let missing = get(addr, "/missing").await;
    until("the work of a 404", || probe.ran() == 2).await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(answered, (200, "accepted".to_owned()));
    assert_eq!(
        ran_before_release, 0,
        "the response did not wait for the work"
    );
    assert_eq!(missing.0, 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_work_makes_a_deadline_bound_call_after_the_request_ended() {
    let probe = Probe::default();
    let running = app(&probe).start().await.expect("start");

    let answered = get(running.http_addr(), "/bounded").await;
    until("the bounded work", || probe.ran() == 1).await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(answered, (200, "bounded".to_owned()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_is_dropped_unrun_for_a_server_error() {
    let probe = Probe::default();
    let running = app(&probe).start().await.expect("start");

    let (status, _) = get(running.http_addr(), "/failed").await;
    let dropped = probe.dropped.load(Ordering::Acquire);
    running.shutdown().await.expect("shutdown");

    assert_eq!(status, 500);
    assert!(
        dropped,
        "the registered work is dropped before the 500 is sent"
    );
    assert_eq!(probe.ran(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_accepts_sixteen_registrations_per_request() {
    let probe = Probe::default();
    let running = app(&probe).start().await.expect("start");

    let answered = get(running.http_addr(), "/many").await;
    until("sixteen registrations", || probe.ran() == 16).await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(answered, (200, "http_after_response_exceeded".to_owned()));
    assert_eq!(probe.ran(), 16);
}

const NOT_YET: u8 = 0;
const RELEASED_FIRST: u8 = 1;
const SHUTDOWN_FIRST: u8 = 2;

/// plugin shutdown 时记下任务跑了几次；`order` 由先到的一方从 `NOT_YET` 改写，区分放行与 shutdown 谁在前。
struct ShutdownWitness {
    probe: Probe,
    order: Arc<AtomicU8>,
    seen_at_shutdown: Arc<AtomicUsize>,
}

impl Plugin for ShutdownWitness {
    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        let _ = self.order.compare_exchange(
            NOT_YET,
            SHUTDOWN_FIRST,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        self.seen_at_shutdown
            .store(self.probe.ran(), Ordering::Release);
        Ok(())
    }
}

/// HTTP drain 开始之后才放行任务，plugin shutdown 仍看到它已跑完：drain 在 tracker 上等了它。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_work_is_awaited_by_the_http_drain() {
    let probe = Probe::default();
    let order = Arc::new(AtomicU8::new(NOT_YET));
    let seen_at_shutdown = Arc::new(AtomicUsize::new(usize::MAX));
    let running = app(&probe)
        .plugin(ShutdownWitness {
            probe: probe.clone(),
            order: order.clone(),
            seen_at_shutdown: seen_at_shutdown.clone(),
        })
        .start()
        .await
        .expect("start");
    let drain = running
        .app()
        .state::<HttpDrainSignal>()
        .expect("HTTP drain signal");

    let answered = get(running.http_addr(), "/gated").await;
    until("the gated work to start", || {
        probe.started.load(Ordering::Acquire)
    })
    .await;
    let shutdown = tokio::spawn(running.shutdown());
    until("the HTTP drain", || drain.0.is_cancelled()).await;
    let released =
        order.compare_exchange(NOT_YET, RELEASED_FIRST, Ordering::AcqRel, Ordering::Acquire);
    probe.gate.add_permits(1);
    shutdown.await.expect("shutdown task").expect("shutdown");

    assert_eq!(answered.0, 200);
    assert_eq!(
        released,
        Ok(NOT_YET),
        "plugin shutdown ran while the work still waited"
    );
    assert_eq!(seen_at_shutdown.load(Ordering::Acquire), 1);
}

/// 不结束的任务让 HTTP drain 等到切片到期再取消，停机把它与连接分开计数；响应已送达的连接不算被取消。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_work_still_running_at_the_drain_deadline_is_cancelled() {
    let probe = Probe::default();
    let running = app(&probe).start().await.expect("start");

    let answered = get(running.http_addr(), "/gated").await;
    until("the gated work to start", || {
        probe.started.load(Ordering::Acquire)
    })
    .await;
    let error = running
        .shutdown()
        .await
        .expect_err("the cancelled work is reported")
        .to_string();

    assert_eq!(answered.0, 200);
    assert!(
        error.contains("HTTP connection drain slice elapsed; cancelled 1 after_response task(s)"),
        "{error}"
    );
    assert!(!error.contains("open connection"), "{error}");
    assert!(probe.dropped.load(Ordering::Acquire));
    assert_eq!(probe.ran(), 0);
}
