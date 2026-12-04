//! 服务端代码订阅 topic：订阅在本进程 topic 表里登记一个 binary 成员，本机与 N>1 时 Fabric 转来的广播走同一扇出。
//! 转发任务及时读空成员的出站队列，背压只落在订阅自己的有界队列上，广播方不会因读得慢的订阅者拿到 `Busy`。

use super::events::lagged;
use super::TopicFanout;
use crate::connection::{create_connection, ConnCtx, ConnectionWire};
use crate::events::event_json_bytes;
use crate::outbound::{ClientFrameReceiver, ConnectionFrame};
use crate::runtime::Runtime;
use crate::AppErr;
use futures_util::task::AtomicWaker;
use futures_util::Stream;
use kxed_runtime::fabric::Reject;
use kxed_runtime::presence::ClientFrame;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::sync::{mpsc, watch};

/// 订阅在进程内缓冲的消息数；读得慢、缓冲满时丢新消息并计 `kxed_topic_subscription_drop_total`。
pub(crate) const SUBSCRIPTION_QUEUE_CAPACITY: usize = 64;

/// topic 上的一条广播：`name` 是 Event 的名字（WebSocket 信封的 `kind`），`payload` 是它的字段；
/// 可靠订阅的 `seq` 是发布序号，普通广播为 0。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TopicMessage {
    pub topic: String,
    pub name: String,
    pub payload: Value,
    #[serde(default)]
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<String>,
}

impl TopicMessage {
    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    /// payload 与约定的类型不符是程序错误，返回 500。
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, AppErr> {
        T::deserialize(&self.payload).map_err(|error| {
            AppErr::internal(format!(
                "topic message {} payload does not decode: {error}",
                self.name
            ))
        })
    }
}

/// `ctx.subscribe_topic(topic)` 返回的消息流；丢弃时结束转发任务并退出 topic，runtime 停止后流结束。
/// 缓冲满、丢过消息时，已入队的消息交付完后流产出一个 code 为 `topic_lagged` 的错误再结束，丢帧不会无声地被跳过。
/// 订阅期间在本进程连接表里占一项，计入 `kxed_connection_registry_entries`，不占 `server.connections.max`。
#[must_use = "dropping the subscription leaves the topic at once"]
pub struct TopicSubscription {
    receiver: mpsc::Receiver<TopicMessage>,
    lag: Arc<Lag>,
    finished: bool,
    pump: tokio::task::AbortHandle,
}

/// 每份订阅各记一份丢帧标志，不读全局计数；转发任务置位后唤醒读端，空队列上的读端才能马上看到。
#[derive(Default)]
struct Lag {
    dropped: AtomicBool,
    waker: AtomicWaker,
}

impl Lag {
    fn mark(&self) {
        self.dropped.store(true, Ordering::Release);
        self.waker.wake();
    }

    fn has_dropped(&self) -> bool {
        self.dropped.load(Ordering::Acquire)
    }
}

impl Stream for TopicSubscription {
    type Item = Result<TopicMessage, AppErr>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.finished {
            return Poll::Ready(None);
        }
        let polled = self.receiver.poll_recv(context);
        match polled {
            Poll::Ready(Some(message)) => Poll::Ready(Some(Ok(message))),
            Poll::Ready(None) => {
                self.finished = true;
                Poll::Ready(self.lag.has_dropped().then(|| Err(lagged())))
            }
            Poll::Pending => {
                self.lag.waker.register(context.waker());
                if !self.lag.has_dropped() {
                    return Poll::Pending;
                }
                // 标志在 poll_recv 之后才置位时队列可能刚被塞满，先交付已入队的消息。
                if let Ok(message) = self.receiver.try_recv() {
                    return Poll::Ready(Some(Ok(message)));
                }
                self.finished = true;
                Poll::Ready(Some(Err(lagged())))
            }
        }
    }
}

impl Drop for TopicSubscription {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

pub(crate) fn subscribe(runtime: &Arc<Runtime>, topic: &str) -> Result<TopicSubscription, Reject> {
    let (connection, frames) = create_connection(runtime, ConnectionWire::Binary, None);
    connection.join(topic)?;
    let termination = connection.inner.termination.subscribe();
    let (sender, receiver) = mpsc::channel(SUBSCRIPTION_QUEUE_CAPACITY);
    let lag = Arc::new(Lag::default());
    let forward = Forward {
        topic: topic.to_owned(),
        topics: runtime.topics.clone(),
        sender,
        lag: lag.clone(),
    };
    let pump = tokio::spawn(forward.run(connection, frames, termination));
    Ok(TopicSubscription {
        receiver,
        lag,
        finished: false,
        pump: pump.abort_handle(),
    })
}

struct Forward {
    topic: String,
    topics: TopicFanout,
    sender: mpsc::Sender<TopicMessage>,
    lag: Arc<Lag>,
}

impl Forward {
    async fn run(
        self,
        connection: ConnCtx,
        mut frames: ClientFrameReceiver,
        mut termination: watch::Receiver<bool>,
    ) {
        let _membership = connection;
        while let Some(queued) = frames.recv_or_terminate(&mut termination).await {
            let (frame, _permits) = queued.into_parts();
            let Some(message) = self.message(frame) else {
                continue;
            };
            match self.sender.try_send(message) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    self.lag.mark();
                    self.topics.record_subscription_drop();
                }
                Err(mpsc::error::TrySendError::Closed(_)) => return,
            }
        }
    }

    /// 本二进制没有登记这个 Event 的 codec 时取不到 JSON，与 WebSocket 成员一样跳过这一帧。
    fn message(&self, frame: ConnectionFrame) -> Option<TopicMessage> {
        #[derive(Deserialize)]
        struct Envelope {
            kind: String,
            body: Value,
            #[serde(default)]
            seq: u64,
            #[serde(default)]
            epoch: Option<String>,
        }
        let ConnectionFrame::Shared(frame @ ClientFrame::Event { .. }) = frame else {
            return None;
        };
        let json = event_json_bytes(&frame).ok()?;
        let envelope: Envelope = serde_json::from_slice(&json).ok()?;
        Some(TopicMessage {
            topic: self.topic.clone(),
            name: envelope.kind,
            payload: envelope.body,
            seq: envelope.seq,
            epoch: envelope.epoch,
        })
    }
}
