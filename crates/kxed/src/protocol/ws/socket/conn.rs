//! 连接句柄 `Conn`：写侧转调连接的 `ConnectionSink`，并记着已加入的 topic，relay 据此判定「已订阅」。

use super::relay::ConnRate;
use crate::topic::TOPICS_PER_CONNECTION_CAPACITY;
use crate::{AppCtx, AppErr};
use kxed_core::{ConnectionId, ConnectionSink, Reject, Uid, Ws};
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::sync::Arc;

/// 可 `Clone` 的连接句柄，handler 取出后能留到别的任务里用。
#[derive(Clone)]
pub struct Conn(Arc<Inner>);

struct Inner {
    app: AppCtx,
    sink: Arc<dyn ConnectionSink>,
    id: Option<ConnectionId>,
    topics: Mutex<BTreeSet<String>>,
    rate: Mutex<ConnRate>,
}

impl Conn {
    pub(super) fn of(ws: &Ws) -> Self {
        Self::from_parts(ws.as_ref().clone(), ws.sink().clone(), ws.connection_id())
    }

    pub(super) fn from_parts(
        app: AppCtx,
        sink: Arc<dyn ConnectionSink>,
        id: Option<ConnectionId>,
    ) -> Self {
        Self(Arc::new(Inner {
            app,
            sink,
            id,
            topics: Mutex::default(),
            rate: Mutex::default(),
        }))
    }

    /// 本进程内的连接标识，传给 `broadcast(..).except(..)` 排除发送者自己。
    pub fn id(&self) -> Option<ConnectionId> {
        self.0.id
    }

    /// 服务端决定的加入。
    /// 同 `ConnectionSink::join`：topic 数达到每连接上限是 `Busy`。
    pub fn join(&self, topic: &str) -> Result<(), Reject> {
        self.0.sink.join(topic)?;
        self.0.topics.lock().insert(topic.to_owned());
        Ok(())
    }

    /// 加入 topic，relay 只接受已加入 topic 上的事件；拒绝空串与含控制字符的内部保留命名空间。
    /// 非法 topic 名 400，topic 数超限 429 `topic_limit_exceeded`。
    pub async fn subscribe(&self, topic: &str) -> Result<(), AppErr> {
        if topic.is_empty() || topic.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
            return Err(AppErr::bad_request(
                "topic name must be non-empty without control characters",
            ));
        }
        // 每连接上限先于登记判定：`ConnectionSink::join` 对超限只给 `Busy`，客户端无从得知该退订再重试。
        if !self.is_joined(topic) && self.0.topics.lock().len() >= TOPICS_PER_CONNECTION_CAPACITY {
            return Err(AppErr::new(
                kxed_core::http::StatusCode::TOO_MANY_REQUESTS,
                "the connection reached its topic limit",
            )
            .with_code("topic_limit_exceeded"));
        }
        self.join(topic).map_err(AppErr::from)
    }

    /// 登记 uid 让 `ctx.push(uid, ..)` 到达这条连接，连接结束时自动解除；带身份的连接已自动登记，匿名连接或要用自己的 uid 时调用。
    /// 连接已关 `Closed`，本进程登记已满 `Busy`。
    pub fn bind(&self, uid: impl Into<Uid>) -> Result<(), Reject> {
        self.0.sink.bind(uid.into())
    }

    pub fn unbind(&self) -> Result<(), Reject> {
        self.0.sink.unbind()
    }

    /// 服务端把连接踢出 topic；客户端不发退订帧也能从这里退出。
    /// 连接已关 `Closed`。
    pub fn leave(&self, topic: &str) -> Result<(), Reject> {
        self.0.sink.leave(topic)?;
        self.0.topics.lock().remove(topic);
        Ok(())
    }

    /// 已加入的 topic，按字节序。
    pub fn topics(&self) -> Vec<String> {
        self.0.topics.lock().iter().cloned().collect()
    }

    /// 关闭连接，客户端按退避重连。
    /// 连接已关 `Closed`。
    pub fn close(&self) -> Result<(), Reject> {
        self.0.sink.close()
    }

    pub(super) fn is_joined(&self, topic: &str) -> bool {
        self.0.topics.lock().contains(topic)
    }

    /// 客户端退订：退出 topic 并忘掉它。
    pub(super) fn unsubscribe(&self, topic: &str) {
        let _ = self.0.sink.leave(topic);
        self.0.topics.lock().remove(topic);
    }

    /// 连接结束时退出全部 topic 并解除登记，返回退出前的 topic 表。
    pub(super) fn retire(&self) -> Vec<String> {
        let topics = self.topics();
        for topic in &topics {
            let _ = self.0.sink.leave(topic);
        }
        self.0.topics.lock().clear();
        let _ = self.0.sink.unbind();
        topics
    }

    pub(super) fn rate(&self) -> &Mutex<ConnRate> {
        &self.0.rate
    }
}

impl AsRef<AppCtx> for Conn {
    fn as_ref(&self) -> &AppCtx {
        &self.0.app
    }
}
