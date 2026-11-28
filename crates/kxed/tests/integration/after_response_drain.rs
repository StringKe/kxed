//! 停机时 HTTP drain 等 `ctx.after_response` 任务结束，graceful 窗口到期与连接一起取消。

use crate::after_response::{app, get, until, Probe};
use kxed::http::HttpDrainSignal;
use kxed::plugin::{Plugin, PluginResult, PluginStop};
use kxed::prelude::*;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;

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

struct Witnessed {
    running: kxed::app::Running,
    drain: Arc<HttpDrainSignal>,
    order: Arc<AtomicU8>,
    seen_at_shutdown: Arc<AtomicUsize>,
}

async fn start_witnessed(probe: &Probe) -> Witnessed {
    let order = Arc::new(AtomicU8::new(NOT_YET));
    let seen_at_shutdown = Arc::new(AtomicUsize::new(usize::MAX));
    let running = app(probe)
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
    Witnessed {
        running,
        drain,
        order,
        seen_at_shutdown,
    }
}

/// HTTP drain 开始之后才放行任务，plugin shutdown 仍看到它已跑完：drain 在 tracker 上等了它。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_work_is_awaited_by_the_http_drain() {
    let probe = Probe::default();
    let witnessed = start_witnessed(&probe).await;

    let answered = get(witnessed.running.http_addr(), "/gated").await;
    until("the gated work to start", || {
        probe.started.load(Ordering::Acquire)
    })
    .await;
    let shutdown = tokio::spawn(witnessed.running.shutdown());
    until("the HTTP drain", || witnessed.drain.0.is_cancelled()).await;
    let released = witnessed.order.compare_exchange(
        NOT_YET,
        RELEASED_FIRST,
        Ordering::AcqRel,
        Ordering::Acquire,
    );
    probe.gate.add_permits(1);
    shutdown.await.expect("shutdown task").expect("shutdown");

    assert_eq!(answered.0, 200);
    assert_eq!(
        released,
        Ok(NOT_YET),
        "plugin shutdown ran while the work still waited"
    );
    assert_eq!(witnessed.seen_at_shutdown.load(Ordering::Acquire), 1);
}

/// handler 登记任务后还在处理时开始停机，HTTP drain 开始之后才产生响应、任务才落进 tracker：drain 仍等它跑完。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_registered_by_a_handler_still_working_at_shutdown_is_awaited() {
    let probe = Probe::default();
    let witnessed = start_witnessed(&probe).await;
    let request = tokio::spawn(get(witnessed.running.http_addr(), "/working"));
    until("the handler to register its work", || {
        probe.entered.load(Ordering::Acquire)
    })
    .await;

    let shutdown = tokio::spawn(witnessed.running.shutdown());
    until("the HTTP drain", || witnessed.drain.0.is_cancelled()).await;
    probe.respond.add_permits(1);
    until("the work to start after the response", || {
        probe.started.load(Ordering::Acquire)
    })
    .await;
    let released = witnessed.order.compare_exchange(
        NOT_YET,
        RELEASED_FIRST,
        Ordering::AcqRel,
        Ordering::Acquire,
    );
    probe.gate.add_permits(1);
    shutdown.await.expect("shutdown task").expect("shutdown");

    let answered = request.await.expect("request task");
    assert_eq!(answered, (200, "worked".to_owned()));
    assert_eq!(
        released,
        Ok(NOT_YET),
        "plugin shutdown ran while the work still waited"
    );
    assert_eq!(witnessed.seen_at_shutdown.load(Ordering::Acquire), 1);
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
