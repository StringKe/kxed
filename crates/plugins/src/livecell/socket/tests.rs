//! 发往浏览器或经代理转发的帧不是 UTF-8 时，帧之前的命令已经执行，重发也得到同一份字节：结局是 `Settled`，且可能已执行。
//! 本机连接上的导航、推送与事件中途追加片段的先后。

use super::{ForwardSlot, chunks, frames, websocket};
use crate::livecell::mesh::scripted::{
    LOADED_MARKER, NavigationWindow, browser_socket, connect_message, navigate_message,
};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::http::ws::{Utf8Bytes, WsError, WsMessage as Message};
use kxed_core::{CallFailure, ConnectionSink, FailureClass, Reject, RequestContext, Uid, Ws};
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellRuntime, PreEscaped, RenderCtx,
    RenderSsr, Viewer,
};
use std::sync::Arc;
use tokio::sync::watch;

const NOT_UTF8: &[u8] = &[b'{', 0xff, 0xfe, b'}'];

struct Unwritten;

impl ConnectionSink for Unwritten {
    fn request_context(&self) -> Option<&RequestContext> {
        None
    }
    fn send_bytes(&self, _: Bytes) -> Result<(), Reject> {
        panic!("a non-UTF-8 frame is never written")
    }
    fn send_text(&self, _: Utf8Bytes) -> Result<(), Reject> {
        panic!("a non-UTF-8 frame is never written")
    }
    fn send_text_wait(&self, _: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        panic!("a non-UTF-8 frame is never written")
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
        Ok(())
    }
    fn terminate(&self) {}
    fn is_terminated(&self) -> bool {
        false
    }
}

fn socket() -> Ws {
    let inbound = futures_util::stream::empty::<Result<Message, WsError>>();
    Ws::with_read_pump(inbound, Arc::new(Unwritten), watch::channel(false).1, None).0
}

#[tokio::test]
async fn a_non_utf8_browser_frame_is_settled_after_the_command_ran() {
    let runtime = LivecellRuntime::default();
    let error = frames::send_bytes(&socket(), &runtime, NOT_UTF8.to_vec())
        .await
        .unwrap_err();
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(error.may_have_executed());
}

/// 本机连接经站内导航进入新页面时，新页面 `load_async` 的结果在命令回复之前完成也要送达浏览器。
#[tokio::test]
async fn a_load_finished_while_a_local_navigation_is_in_flight_reaches_the_browser() {
    let runtime = Arc::new(LivecellRuntime::default());
    let window = NavigationWindow::register(&runtime);
    let page = runtime
        .mount("/leaving", None, Viewer::anonymous())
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

    let navigate = navigate_message(&page).to_string();
    inbound.send(Message::Text(navigate.into())).unwrap();
    window.load_before_leaving().await;
    let mut index = 1;
    while !browser
        .frame(index)
        .await
        .to_string()
        .contains(LOADED_MARKER)
    {
        index += 1;
    }
    session.abort();
}

struct Streaming;

impl LiveComponent for Streaming {
    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        for index in 0..3 {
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

/// 本机连接上 `append_html` 的每一段各成一帧，按调用顺序写给浏览器，全部早于事件回执。
#[tokio::test]
async fn append_html_frames_reach_a_local_socket_before_the_receipt() {
    let runtime = Arc::new(LivecellRuntime::default());
    runtime.page("/stream", || Streaming).unwrap();
    let page = runtime
        .mount("/stream", None, Viewer::anonymous())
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
    event["event_id"] = "stream".into();
    inbound
        .send(Message::Text(event.to_string().into()))
        .unwrap();
    for index in 0..3 {
        let frame = browser.frame(index + 1).await;
        assert!(frame["event_id"].is_null(), "{frame}");
        assert_eq!(frame["effects"][0]["kind"], "append", "{frame}");
        assert_eq!(frame["effects"][0]["target"], "log", "{frame}");
        assert_eq!(
            frame["effects"][0]["html"],
            format!("<li>{index}</li>"),
            "{frame}"
        );
    }
    let receipt = browser.frame(4).await;
    assert_eq!(receipt["event_id"], "stream", "{receipt}");
    assert!(
        !receipt.to_string().contains("\"append\""),
        "every fragment went out as its own frame: {receipt}"
    );
    session.abort();
}

#[tokio::test]
async fn a_non_utf8_proxy_frame_is_settled_after_the_owner_ran() {
    let runtime = LivecellRuntime::default();
    let error = chunks::send_body(&socket(), &runtime, NOT_UTF8)
        .await
        .unwrap_err();
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(error.may_have_executed());
}

struct SlowCommand;

impl LiveComponent for SlowCommand {
    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        ctx.skip_render();
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        kxed_view::view! {
            <div>"slow"</div>
        }
    }
}

/// 耗时 150ms 的命令必须在入队/执行前立即发出 ack（<50ms），150ms 后再返回业务 response。
#[tokio::test]
async fn command_ack_arrives_before_slow_150ms_handler_finishes() {
    let runtime = Arc::new(LivecellRuntime::default());
    runtime.page("/slow-ack", || SlowCommand).unwrap();
    let page = runtime
        .mount("/slow-ack", None, Viewer::anonymous())
        .await
        .unwrap();
    let (_open, stop) = watch::channel(false);
    let (socket, browser, inbound) = browser_socket(stop);
    let session = tokio::spawn(websocket(
        socket,
        runtime.clone(),
        Arc::new(ForwardSlot::new()),
    ));

    let mut connect: serde_json::Value = serde_json::from_slice(&connect_message(&page)).unwrap();
    connect["payload"] = serde_json::json!({ "ack": true });
    inbound
        .send(Message::Text(connect.to_string().into()))
        .unwrap();
    assert_eq!(browser.frame(0).await["event_id"], "connect");

    let mut event = navigate_message(&page);
    event["event_id"] = "slow-1".into();
    let started = std::time::Instant::now();
    inbound
        .send(Message::Text(event.to_string().into()))
        .unwrap();

    let ack = browser.frame(1).await;
    let ack_ms = started.elapsed().as_millis();
    assert_eq!(ack["$kxed"], "ack", "{ack}");
    assert_eq!(ack["id"], "slow-1", "{ack}");
    assert!(
        ack_ms < 50,
        "ack must arrive within 50ms before slow handler completes, got {ack_ms}ms"
    );

    let response = browser.frame(2).await;
    let resp_ms = started.elapsed().as_millis();
    assert_eq!(response["event_id"], "slow-1", "{response}");
    assert!(
        resp_ms >= 140,
        "response must arrive after 150ms handler completes, got {resp_ms}ms"
    );
    eprintln!("[ack-timing] livecell::socket slow-150ms: ack={ack_ms}ms response={resp_ms}ms");
    session.abort();
}

struct TopicPage(&'static str);

impl LiveComponent for TopicPage {
    async fn mount(&mut self, ctx: &mut kxed_livecell::MountCtx<'_>) -> LiveResult {
        ctx.subscribe(self.0);
        Ok(())
    }

    async fn info(
        &mut self,
        _message: &kxed_livecell::TopicMessage,
        _ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        self.0
    }
}

/// 同一条已打开的本地 WS 上收到新页的 `connect` 帧时直接切绑订阅，不断开连接且可立即收到新页推送。
#[tokio::test]
async fn open_local_websocket_rebinds_to_new_page_on_connect_without_disconnect() {
    let runtime = Arc::new(LivecellRuntime::default());
    runtime.page("/page-a", || TopicPage("topic:a")).unwrap();
    runtime.page("/page-b", || TopicPage("topic:b")).unwrap();
    let page_a = runtime
        .mount("/page-a", None, Viewer::anonymous())
        .await
        .unwrap();
    let page_b = runtime
        .mount("/page-b", Some(&page_a.session), Viewer::anonymous())
        .await
        .unwrap();
    let (_open, stop) = watch::channel(false);
    let (socket, browser, inbound) = browser_socket(stop);
    let session = tokio::spawn(websocket(
        socket,
        runtime.clone(),
        Arc::new(ForwardSlot::new()),
    ));

    inbound
        .send(Message::Text(
            String::from_utf8(connect_message(&page_a).to_vec())
                .unwrap()
                .into(),
        ))
        .unwrap();
    let first = browser.frame(0).await;
    assert_eq!(first["page"], page_a.page);
    assert_eq!(first["event_id"], "connect");

    // 模拟用户通过 HTTP POST 切页到 page_b 后，在同一条 WS 上发 connect(page_b) 切绑。
    let mut rebind: serde_json::Value = serde_json::from_slice(&connect_message(&page_b)).unwrap();
    rebind["event_id"] = "rebind-b".into();
    inbound
        .send(Message::Text(rebind.to_string().into()))
        .unwrap();
    let second = browser.frame(1).await;
    assert_eq!(second["page"], page_b.page, "{second}");
    assert_eq!(second["event_id"], "rebind-b", "{second}");

    // 切绑后推送到 page_b 订阅 topic 的事件应立即在原连接上送达。
    runtime
        .publish("topic:b", "rebound:ping", serde_json::json!({ "ok": true }))
        .await
        .unwrap();
    let pushed = browser.frame(2).await;
    assert_eq!(pushed["page"], page_b.page, "{pushed}");
    assert!(
        pushed["effects"]
            .as_array()
            .is_some_and(|effects| !effects.is_empty()),
        "{pushed}"
    );

    session.abort();
}

#[tokio::test]
async fn acknowledgement_yields_to_the_writer_before_command_execution() {
    let (_open, stop) = watch::channel(false);
    let (socket, browser, _inbound) = browser_socket(stop);
    for (index, id) in ["a", "用户界面", "event/123", "quoted-\"id", "math\\path"]
        .into_iter()
        .enumerate()
    {
        let ack = chunks::send_ack(&socket, id);
        tokio::pin!(ack);
        assert!(futures_util::poll!(&mut ack).is_pending());
        assert_eq!(browser.len(), index + 1);
        let frame = browser.frame(index).await;
        assert_eq!(frame["$kxed"], "ack");
        assert_eq!(frame["id"], id);
        assert!(ack.await.unwrap().is_continue());
        assert_eq!(browser.len(), index + 1);
    }
}
