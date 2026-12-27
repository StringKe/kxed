use super::*;
use crate::livecell::mesh::scripted::{browser_socket, connect_message, navigate_message};
use crate::livecell::socket::{ForwardSlot, websocket};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::http::ws::{Utf8Bytes, WsError, WsMessage as Message};
use kxed_core::plugin::{Plugin, PluginResult, PluginRun, PluginTasks};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_core::{ConnectionSink, Reject, RequestContext, Uid};
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, PreEscaped, RenderCtx, RenderSsr,
};
use std::sync::atomic::AtomicUsize;
use tokio::sync::watch;

struct SlowSink {
    send_started: Arc<Notify>,
    release_send: Arc<Notify>,
    closed: Arc<AtomicBool>,
    sent_count: Arc<AtomicUsize>,
}

impl ConnectionSink for SlowSink {
    fn request_context(&self) -> Option<&RequestContext> {
        None
    }
    fn send_bytes(&self, _: Bytes) -> Result<(), Reject> {
        Ok(())
    }
    fn send_text(&self, _: Utf8Bytes) -> Result<(), Reject> {
        Ok(())
    }
    fn send_text_wait(&self, _: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        self.sent_count.fetch_add(1, Ordering::AcqRel);
        self.send_started.notify_one();
        let release = Arc::clone(&self.release_send);
        Box::pin(async move {
            release.notified().await;
            Ok(())
        })
    }
    fn bind(&self, _: Uid) -> Result<(), Reject> {
        Ok(())
    }
    fn unbind(&self) -> Result<(), Reject> {
        Ok(())
    }
    fn join(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }
    fn leave(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }
    fn close(&self) -> Result<(), Reject> {
        self.closed.store(true, Ordering::Release);
        Ok(())
    }
    fn terminate(&self) {}
    fn is_terminated(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
}

struct BurstStreaming {
    first_send_started: Arc<Notify>,
}

impl LiveComponent for BurstStreaming {
    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        ctx.append_html("log", PreEscaped("<li>0</li>".to_owned()));
        self.first_send_started.notified().await;
        for index in 1..=6 {
            ctx.append_html("log", PreEscaped(format!("<li>{index}</li>")));
        }
        ctx.skip_render();
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        kxed_view::view! {
            <ol data-livecell-id="log" id="lc-log"></ol>
        }
    }
}

/// 慢客户端阻塞在写帧期间，后续 `append_html` 帧填满有界缓冲后立即触发背压并关闭连接，避免无界堆积。
#[tokio::test]
async fn append_html_bounded_buffer_closes_slow_socket_on_overflow() {
    struct TaskScope;
    impl Plugin for TaskScope {
        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            ctx.provide(ctx.tasks()?)?;
            Ok(())
        }
    }

    let mut running = PluginHarness::new().plugin(TaskScope).boot().await.unwrap();
    let tasks = running.require_state::<PluginTasks>().unwrap();
    let commands = CommandTasks::installed(tasks.as_ref().clone());

    let send_started = Arc::new(Notify::new());
    let release_send = Arc::new(Notify::new());
    let closed = Arc::new(AtomicBool::new(false));
    let sent_count = Arc::new(AtomicUsize::new(0));

    let runtime = Arc::new(LivecellRuntime::default());
    let started_for_component = Arc::clone(&send_started);
    runtime
        .page("/burst", move || BurstStreaming {
            first_send_started: Arc::clone(&started_for_component),
        })
        .unwrap();
    let page = runtime
        .mount("/burst", None, Viewer::anonymous())
        .await
        .unwrap();

    let sink = Arc::new(SlowSink {
        send_started,
        release_send,
        closed: Arc::clone(&closed),
        sent_count: Arc::clone(&sent_count),
    });
    let inbound = futures_util::stream::empty::<Result<Message, WsError>>();
    let (socket, _) = Ws::with_read_pump(inbound, sink, watch::channel(false).1, None);

    let mut event = navigate_message(&page);
    event["event_id"] = "burst-1".into();
    let decoded = runtime
        .decode_command(event.to_string().as_bytes())
        .unwrap();

    let flow = tokio::time::timeout(
        EVENT_LIMIT,
        handle_with_frames_bounded(
            &socket,
            runtime.as_ref(),
            &commands,
            decoded,
            &Viewer::anonymous(),
            2,
        ),
    )
    .await
    .expect("backpressure must interrupt stalled send without timing out")
    .unwrap();

    assert!(flow.is_break(), "overflow must break connection loop");
    assert!(
        closed.load(Ordering::Acquire),
        "slow socket must be closed on frame buffer overflow"
    );
    assert_eq!(sent_count.load(Ordering::Acquire), 1);
    running.shutdown().await.unwrap();
}

struct GatedStreaming {
    gate: Arc<Notify>,
}

impl LiveComponent for GatedStreaming {
    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        ctx.append_html("log", PreEscaped("<li>early</li>".to_owned()));
        self.gate.notified().await;
        ctx.skip_render();
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        kxed_view::view! {
            <ol data-livecell-id="log" id="lc-log"></ol>
        }
    }
}

/// 命令尚未结束时，已产生的 `append_html` 帧必须优先写出给浏览器，不能被命令分支饿死。
#[tokio::test]
async fn append_html_flushes_frame_while_command_is_still_running() {
    let gate = Arc::new(Notify::new());
    let runtime = Arc::new(LivecellRuntime::default());
    let gate_for_component = Arc::clone(&gate);
    runtime
        .page("/gated-stream", move || GatedStreaming {
            gate: Arc::clone(&gate_for_component),
        })
        .unwrap();
    let page = runtime
        .mount("/gated-stream", None, Viewer::anonymous())
        .await
        .unwrap();

    let (_open, stop) = watch::channel(false);
    let (socket, browser, inbound) = browser_socket(stop);
    let session = tokio::spawn(websocket(
        socket,
        runtime.clone(),
        Arc::new(ForwardSlot::new()),
    ));
    let connect = String::from_utf8(connect_message(&page).to_vec()).unwrap();
    inbound.send(Message::Text(connect.into())).unwrap();
    assert_eq!(browser.frame(0).await["event_id"], "connect");

    let mut event = navigate_message(&page);
    event["event_id"] = "gated-1".into();
    inbound
        .send(Message::Text(event.to_string().into()))
        .unwrap();

    let early = tokio::time::timeout(EVENT_LIMIT, browser.frame(1))
        .await
        .expect("early append_html frame must flush before command completes");
    assert_eq!(early["effects"][0]["html"], "<li>early</li>", "{early}");

    gate.notify_one();
    let receipt = tokio::time::timeout(EVENT_LIMIT, browser.frame(2))
        .await
        .expect("receipt must arrive after gate release");
    assert_eq!(receipt["event_id"], "gated-1", "{receipt}");
    session.abort();
}
