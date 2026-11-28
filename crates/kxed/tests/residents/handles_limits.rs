//! `#[kxed::handles]` 路径的上限与解码：消息超过 `max_call` 在发出前得到 `TooLarge`，handler 不执行；
//! reply 超过 `max_reply` 时 handler 已执行，调用方得到 `ReplyUndeliverable`，owner 侧按 too_large 计数；
//! 入站帧准入时解出的消息直接交给 handler，本机与远端调用各只解码一次，结果相同。

use kxed::prelude::*;
use kxed::resident::{ResidentCallError, ResidentService};
use kxed_runtime::resident::{
    decode_bounded, dispatch_call, encode_bounded, ResidentCallFrame, ResidentCallReply,
    ResidentId, ResidentMessage, WIRE_MAX_PAYLOAD,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};

static DECODES: AtomicUsize = AtomicUsize::new(0);
static HANDLED: AtomicUsize = AtomicUsize::new(0);

/// 每解码一次计数一次，用来证明消息体只解一次。
#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
struct Echo(String);

impl From<String> for Echo {
    fn from(text: String) -> Self {
        DECODES.fetch_add(1, Ordering::SeqCst);
        Echo(text)
    }
}

impl From<Echo> for String {
    fn from(Echo(text): Echo) -> Self {
        text
    }
}

#[derive(Serialize, Deserialize)]
struct Expand(usize);

struct Limits;

#[kxed::resident(
    name = "kxed.tests.handles-limits",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
)]
impl Resident for Limits {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(Limits)
    }
}

#[kxed::handles]
impl Handles<Echo> for Limits {
    type Reply = String;

    async fn handle(&mut self, Echo(text): Echo, _: &ResidentCtx) -> Result<String, String> {
        HANDLED.fetch_add(1, Ordering::SeqCst);
        Ok(text)
    }
}

#[kxed::handles]
impl Handles<Expand> for Limits {
    type Reply = String;

    async fn handle(&mut self, Expand(len): Expand, _: &ResidentCtx) -> Result<String, String> {
        HANDLED.fetch_add(1, Ordering::SeqCst);
        Ok("x".repeat(len))
    }
}

fn remote_echo(id: &str, text: &str) -> bytes::Bytes {
    let call = <Echo as ResidentMessage<Limits>>::into_call(Echo(text.to_owned())).unwrap();
    let frame = ResidentCallFrame {
        kind: <Limits as Resident>::KEY,
        id: ResidentId::new(id).unwrap(),
        call: encode_bounded(&call, WIRE_MAX_PAYLOAD).unwrap(),
        reply_limit: 64,
        hops: 0,
        budget_ms: 10_000,
    };
    encode_bounded(&frame, WIRE_MAX_PAYLOAD).unwrap()
}

fn echoed(reply: &[u8]) -> Option<String> {
    match decode_bounded::<ResidentCallReply>(reply).expect("call reply decodes") {
        ResidentCallReply::Ok(value) => {
            let reply =
                decode_bounded::<<Limits as Resident>::Reply>(&value).expect("reply decodes");
            <Echo as ResidentMessage<Limits>>::from_reply(reply)
        }
        _ => None,
    }
}

#[tokio::test]
async fn handles_messages_follow_the_declared_limits_and_decode_once() {
    let running = App::new()
        .config(crate::support::ephemeral())
        .start()
        .await
        .unwrap();
    let service = running
        .state::<ResidentService>()
        .expect("ResidentService state");
    let room = running.resident::<Limits>("limits-1");

    let handled = HANDLED.load(Ordering::SeqCst);
    let oversized = room.call(Echo("x".repeat(100))).await;
    assert!(
        matches!(oversized, Err(ResidentCallError::TooLarge)),
        "{oversized:?}"
    );
    assert_eq!(
        HANDLED.load(Ordering::SeqCst),
        handled,
        "rejected before the handler"
    );

    let before = service.metrics_snapshot();
    let undeliverable = room.call(Expand(100)).await;
    assert!(
        matches!(undeliverable, Err(ResidentCallError::ReplyUndeliverable)),
        "{undeliverable:?}"
    );
    assert_eq!(
        HANDLED.load(Ordering::SeqCst),
        handled + 1,
        "the handler ran"
    );
    let after = service.metrics_snapshot();
    assert_eq!(
        after.handle_call_too_large,
        before.handle_call_too_large + 1
    );
    let fits: String = room.call(Expand(8)).await.unwrap();
    assert_eq!(fits, "xxxxxxxx");

    let decodes = DECODES.load(Ordering::SeqCst);
    let local: String = room.call(Echo("hello".to_owned())).await.unwrap();
    assert_eq!(
        DECODES.load(Ordering::SeqCst),
        decodes + 1,
        "a local call decodes once"
    );
    let reply = dispatch_call(service.clone(), remote_echo("limits-1", "hello")).await;
    assert_eq!(echoed(&reply), Some(local));
    assert_eq!(
        DECODES.load(Ordering::SeqCst),
        decodes + 2,
        "an inbound call decodes once"
    );
    running.shutdown().await.unwrap();
}
