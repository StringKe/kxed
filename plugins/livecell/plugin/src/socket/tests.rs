//! 发往浏览器或经代理转发的帧不是 UTF-8 时，帧之前的命令已经执行，重发也得到同一份字节：结局是 `Settled`，且可能已执行。

use super::{chunks, frames};
use axum::extract::ws::{Message, Utf8Bytes};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::{CallFailure, ConnectionSink, FailureClass, Reject, RequestContext, Uid, Ws};
use kxed_livecell::LivecellRuntime;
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

#[tokio::test]
async fn a_non_utf8_proxy_frame_is_settled_after_the_owner_ran() {
    let runtime = LivecellRuntime::default();
    let error = chunks::send_body(&socket(), &runtime, NOT_UTF8)
        .await
        .unwrap_err();
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(error.may_have_executed());
}
