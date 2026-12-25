use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::http::ws::{Utf8Bytes, WsMessage};
use kxed_core::{ConnectionSink, Reject, RequestContext, Uid};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

/// 连接写入面上发生的事件，供 main 断言 kernel 调用了哪些 `ConnectionSink` 方法。
#[derive(Clone, Default)]
pub struct SinkEvents(Arc<Mutex<Vec<String>>>);

impl SinkEvents {
    fn record(&self, event: impl Into<String>) {
        self.0.lock().expect("sink events").push(event.into());
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.0.lock().expect("sink events").clone()
    }
}

/// 只依赖 kxed-core 的 host 自行实现的连接写入面。出站帧经无界 channel 交给
/// 写侧任务，因此同步的 `send_text` 不需要 await 就能落到真实 socket。
pub struct FixtureSink {
    outbound: UnboundedSender<WsMessage>,
    request: RequestContext,
    events: SinkEvents,
    terminated: AtomicBool,
}

impl FixtureSink {
    pub fn new(
        outbound: UnboundedSender<WsMessage>,
        request: RequestContext,
        events: SinkEvents,
    ) -> Self {
        Self {
            outbound,
            request,
            events,
            terminated: AtomicBool::new(false),
        }
    }

    fn enqueue(&self, message: WsMessage) -> Result<(), Reject> {
        self.outbound.send(message).map_err(|_| Reject::Closed)
    }
}

impl ConnectionSink for FixtureSink {
    fn request_context(&self) -> Option<&RequestContext> {
        Some(&self.request)
    }

    fn send_bytes(&self, bytes: Bytes) -> Result<(), Reject> {
        self.enqueue(WsMessage::Binary(bytes))
    }

    fn send_text(&self, text: Utf8Bytes) -> Result<(), Reject> {
        self.enqueue(WsMessage::Text(text))
    }

    fn send_text_wait(&self, text: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        Box::pin(async move { self.send_text(text) })
    }

    fn bind(&self, uid: Uid) -> Result<(), Reject> {
        self.events
            .record(format!("bind:{}", String::from_utf8_lossy(&uid.0)));
        Ok(())
    }

    fn unbind(&self) -> Result<(), Reject> {
        self.events.record("unbind");
        Ok(())
    }

    fn join(&self, topic: &str) -> Result<(), Reject> {
        self.events.record(format!("join:{topic}"));
        Ok(())
    }

    fn leave(&self, topic: &str) -> Result<(), Reject> {
        self.events.record(format!("leave:{topic}"));
        Ok(())
    }

    fn close(&self) -> Result<(), Reject> {
        self.events.record("close");
        self.terminate();
        self.enqueue(WsMessage::Close(None))
    }

    fn terminate(&self) {
        if !self.terminated.swap(true, Ordering::SeqCst) {
            self.events.record("terminate");
        }
    }

    fn is_terminated(&self) -> bool {
        self.terminated.load(Ordering::SeqCst)
    }
}
