use crate::ServerMessage;
use crate::runtime::{LivecellRuntime, TopicMessage};
use std::sync::Arc;

/// 事件、查询与通知命令在收尾时已编码一次，`encoded` 带着这份字节；重放与导航结果没有。
pub(in crate::runtime) struct Handled {
    pub(super) response: Arc<ServerMessage>,
    pub(super) encoded: Option<Vec<u8>>,
    publishes: Vec<TopicMessage>,
}

impl Handled {
    pub(super) fn encoded(response: Arc<ServerMessage>, encoded: Vec<u8>) -> Self {
        Self {
            response,
            encoded: Some(encoded),
            publishes: Vec::new(),
        }
    }

    pub(super) fn with_publishes(mut self, publishes: Vec<TopicMessage>) -> Self {
        self.publishes = publishes;
        self
    }

    pub(super) fn take_publishes(&mut self) -> Vec<TopicMessage> {
        std::mem::take(&mut self.publishes)
    }
}

impl From<Arc<ServerMessage>> for Handled {
    fn from(response: Arc<ServerMessage>) -> Self {
        Self {
            response,
            encoded: None,
            publishes: Vec::new(),
        }
    }
}

impl LivecellRuntime {
    pub(super) async fn dispatch_publishes(&self, page: &str, publishes: Vec<TopicMessage>) {
        for message in publishes {
            if let Err(error) = self
                .publish(&message.topic, message.name, message.payload)
                .await
            {
                tracing::warn!(
                    target: "kxed::livecell",
                    page = %page,
                    topic = %message.topic,
                    error = %error,
                    "livecell event publish failed"
                );
            }
        }
    }
}
