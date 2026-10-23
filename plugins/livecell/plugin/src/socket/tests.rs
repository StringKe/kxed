//! 发往浏览器或经代理转发的帧不是 UTF-8 时，帧之前的命令已经执行，重发也得到同一份字节：结局是 `Settled`，且可能已执行。
//! 本机连接上的导航与推送先后。

use super::{chunks, frames, websocket, ForwardSlot};
use crate::mesh::scripted::{
    browser_socket, connect_message, navigate_message, NavigationWindow, LOADED_MARKER,
};
use axum::extract::ws::{Message, Utf8Bytes};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::{CallFailure, ConnectionSink, FailureClass, Reject, RequestContext, Uid, Ws};
use kxed_livecell::{LivecellRuntime, Viewer};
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
    let inbound = futures_util::stream::empty::<Result<Message, axum::Error>>();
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

#[tokio::test]
async fn a_non_utf8_proxy_frame_is_settled_after_the_owner_ran() {
    let runtime = LivecellRuntime::default();
    let error = chunks::send_body(&socket(), &runtime, NOT_UTF8)
        .await
        .unwrap_err();
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(error.may_have_executed());
}
