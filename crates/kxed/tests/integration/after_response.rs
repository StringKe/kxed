//! `ctx.after_response`：响应写完后执行，5xx 不执行，每个请求至多 16 个；停机的 HTTP drain 见 `after_response_drain`。

use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// `entered` 与 `respond` 属于 `/working` 的 handler：登记任务后停在 `respond` 上，放行才产生响应。
#[derive(Clone)]
pub(crate) struct Probe {
    pub(crate) started: Arc<AtomicBool>,
    pub(crate) ran: Arc<AtomicUsize>,
    pub(crate) dropped: Arc<AtomicBool>,
    pub(crate) gate: Arc<Semaphore>,
    pub(crate) entered: Arc<AtomicBool>,
    pub(crate) respond: Arc<Semaphore>,
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            started: Arc::default(),
            ran: Arc::default(),
            dropped: Arc::default(),
            gate: Arc::new(Semaphore::new(0)),
            entered: Arc::default(),
            respond: Arc::new(Semaphore::new(0)),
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
    fn gated(&self) -> impl Future<Output = Result<(), AppErr>> + Send + 'static + use<> {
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

    fn counted(&self) -> impl Future<Output = Result<(), AppErr>> + Send + 'static + use<> {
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

    pub(crate) fn ran(&self) -> usize {
        self.ran.load(Ordering::Acquire)
    }
}

pub(crate) fn app(probe: &Probe) -> App {
    let (gated, working, bounded, failed, missing, many) = (
        probe.clone(),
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
            router.get("/working", move |ctx: AppCtx| {
                let probe = working.clone();
                async move {
                    let work = probe.gated();
                    ctx.after_response(move |_ctx| work)?;
                    probe.entered.store(true, Ordering::Release);
                    let _respond = probe.respond.acquire().await.expect("respond gate");
                    Ok::<_, AppErr>("worked")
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

pub(crate) async fn get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let response = client
        .get(format!("http://{addr}{path}"))
        .send()
        .await
        .expect("request");
    let status = response.status().as_u16();
    (status, response.text().await.expect("body"))
}

pub(crate) async fn until(what: &str, ready: impl Fn() -> bool) {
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
