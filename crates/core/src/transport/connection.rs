use super::ws::WsFrame;
use crate::{Identity, Reject, RequestContext, Uid};
use axum::extract::ws::Utf8Bytes;
use bytes::Bytes;
use futures_util::future::BoxFuture;
use std::sync::Arc;

type OutboundFilterFn = Arc<dyn Fn(&str, WsFrame) -> Option<WsFrame> + Send + Sync>;

/// 连接对 handler 暴露的写入面。kernel 只描述能力，实现由 facade 在真实 runtime 上提供，
/// 第三方 plugin 因此能只依赖 kxed-core 写出完整的 WebSocket handler。异步方法返回
/// `BoxFuture` 以保持 object-safe，泛型 event 发送留在 facade 扩展 trait。
pub trait ConnectionSink: Send + Sync + 'static {
    fn request_context(&self) -> Option<&RequestContext>;

    fn send_bytes(&self, bytes: Bytes) -> Result<(), Reject>;

    /// 文本以已校验的 `Utf8Bytes` 传入，实现直接入队，不再做一次 UTF-8 校验。
    fn send_text(&self, text: Utf8Bytes) -> Result<(), Reject>;

    /// 唯一的等待型发送。实现必须同时受有界超时与连接 termination 收口，不允许无限等待。
    fn send_text_wait(&self, text: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>>;

    fn bind(&self, uid: Uid) -> Result<(), Reject>;

    fn unbind(&self) -> Result<(), Reject>;

    fn join(&self, topic: &str) -> Result<(), Reject>;

    fn leave(&self, topic: &str) -> Result<(), Reject>;

    /// 加入 topic 并把连接以已绑定的 uid 和 JSON 元数据登记为成员；不支持成员跟踪的实现返回 `NoRoute`。
    fn join_with(&self, topic: &str, meta: Bytes) -> Result<(), Reject> {
        let _ = (topic, meta);
        Err(Reject::NoRoute)
    }

    fn close(&self) -> Result<(), Reject>;

    /// 装上 `Ws::filter_outbound` 的回调，替换上一个；不支持出站过滤的实现返回 `NoRoute`。
    fn set_outbound_filter(&self, filter: OutboundFilterFn) -> Result<(), Reject> {
        let _ = filter;
        Err(Reject::NoRoute)
    }

    /// 请求终止连接，实现必须幂等。
    fn terminate(&self);

    fn is_terminated(&self) -> bool;

    fn identity(&self) -> Option<Arc<Identity>> {
        self.request_context()?.identity()
    }

    fn identity_of(&self, guard: &str) -> Option<Arc<Identity>> {
        self.request_context()?.identity_of(guard)
    }
}

impl dyn ConnectionSink {
    /// 泛型取 state 无法进入 object-safe trait，作为 `dyn` 的固有方法提供。
    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.request_context()?.state::<T>()
    }
}
