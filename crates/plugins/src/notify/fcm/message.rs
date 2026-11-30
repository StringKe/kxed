use super::FcmError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// `FcmChannel` 从 `Notification::to_channel` 消费的标准 JSON 载荷；业务侧可直接构造并调用 [`Self::to_value`]。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FcmMessage {
    /// 目标设备的 FCM Registration Token。
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub data: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apns: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webpush: Option<Value>,
}

impl FcmMessage {
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    #[must_use]
    pub fn data_entry(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.data.insert(key.into(), value.into());
        self
    }

    #[must_use]
    pub fn data(mut self, data: BTreeMap<String, String>) -> Self {
        self.data = data;
        self
    }

    #[must_use]
    pub fn android(mut self, config: Value) -> Self {
        self.android = Some(config);
        self
    }

    #[must_use]
    pub fn apns(mut self, config: Value) -> Self {
        self.apns = Some(config);
        self
    }

    #[must_use]
    pub fn webpush(mut self, config: Value) -> Self {
        self.webpush = Some(config);
        self
    }

    /// 编码为 `serde_json::Value`，供 `Notification::to_channel` 直接返回。
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("FcmMessage is always JSON serializable")
    }

    /// 组装 FCM HTTP v1 `/messages:send` 请求体（`{"message": { ... }}`）。
    pub(super) fn to_wire_body(&self) -> Result<Value, FcmError> {
        let token = self.token.trim();
        if token.is_empty() {
            return Err(FcmError::InvalidRequest(
                "fcm message device token must be non-empty".to_owned(),
            ));
        }
        let mut message = Map::new();
        message.insert("token".to_owned(), Value::String(token.to_owned()));
        if self.title.is_some() || self.body.is_some() {
            let mut notification = Map::new();
            if let Some(title) = &self.title {
                notification.insert("title".to_owned(), Value::String(title.clone()));
            }
            if let Some(body) = &self.body {
                notification.insert("body".to_owned(), Value::String(body.clone()));
            }
            message.insert("notification".to_owned(), Value::Object(notification));
        }
        if !self.data.is_empty() {
            let data = self
                .data
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect();
            message.insert("data".to_owned(), Value::Object(data));
        }
        if let Some(android) = &self.android {
            message.insert("android".to_owned(), android.clone());
        }
        if let Some(apns) = &self.apns {
            message.insert("apns".to_owned(), apns.clone());
        }
        if let Some(webpush) = &self.webpush {
            message.insert("webpush".to_owned(), webpush.clone());
        }
        let mut root = Map::new();
        root.insert("message".to_owned(), Value::Object(message));
        Ok(Value::Object(root))
    }
}
