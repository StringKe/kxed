use super::super::RuntimeError;
use crate::{LiveError, LiveResult};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// topic、名字与 payload 序列化后的合计上限：消息是「发生了什么」，不是数据本身，
/// 订阅页在 `info` 里按它重新取数；N>1 时整条消息内联进一帧 relay tell。
pub const MAX_TOPIC_MESSAGE_BYTES: usize = 32 * 1024;

/// `LivecellRuntime::publish` 送到订阅页 `LiveComponent::info` 的消息。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TopicMessage {
    pub topic: String,
    pub name: String,
    pub payload: Value,
}

impl TopicMessage {
    pub fn new(topic: impl Into<String>, name: impl Into<String>, payload: Value) -> Self {
        Self {
            topic: topic.into(),
            name: name.into(),
            payload,
        }
    }

    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    /// payload 与发布方约定的类型不符是程序错误，按内部错误返回，不进页面文案。
    pub fn decode<T: DeserializeOwned>(&self) -> LiveResult<T> {
        T::deserialize(&self.payload).map_err(|error| {
            LiveError::internal(format!(
                "topic message {} payload does not decode: {error}",
                self.name
            ))
        })
    }

    /// 空 topic 留给 `MountCtx::load_async` 的结果：宿主据此认出只属于本页的加载结果，`publish` 不能冒充。
    pub(crate) fn check(&self) -> Result<(), RuntimeError> {
        if self.topic.is_empty() {
            return Err(RuntimeError::InvalidMessage);
        }
        let payload = serde_json::to_vec(&self.payload)
            .map_err(|error| RuntimeError::Serialization(error.to_string()))?;
        let bytes = self.topic.len() + self.name.len() + payload.len();
        if bytes > MAX_TOPIC_MESSAGE_BYTES {
            return Err(RuntimeError::ResourceLimit {
                resource: "topic message bytes",
                limit: MAX_TOPIC_MESSAGE_BYTES,
            });
        }
        Ok(())
    }
}
