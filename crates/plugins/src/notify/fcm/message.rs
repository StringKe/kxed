use super::wire;
use super::FcmError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// FCM HTTP v1 投递目标：单设备 Registration Token、主题 Topic 或布尔条件表达式。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FcmTarget {
    Token(String),
    Topic(String),
    Condition(String),
}

impl Default for FcmTarget {
    fn default() -> Self {
        Self::Token(String::new())
    }
}

impl FcmTarget {
    pub fn as_token(&self) -> Option<&str> {
        match self {
            Self::Token(token) => Some(token.as_str()),
            Self::Topic(_) | Self::Condition(_) => None,
        }
    }
}

/// `FcmChannel` 从 `Notification::to_channel` 消费的标准 JSON 载荷；业务侧可直接构造并调用 [`Self::to_value`]。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FcmMessage {
    /// 投递目标（序列化为扁平的 `token`、`topic` 或 `condition` 字段，兼容既有 `{"token": "..."}` 格式）。
    pub target: FcmTarget,
    pub title: Option<String>,
    pub body: Option<String>,
    pub image: Option<String>,
    pub data: BTreeMap<String, String>,
    pub android: Option<Value>,
    pub apns: Option<Value>,
    pub webpush: Option<Value>,
    pub fcm_options: Option<Value>,
    pub validate_only: bool,
    pub credential_key: Option<String>,
}

impl FcmMessage {
    pub fn new(token: impl Into<String>) -> Self {
        Self::with_target(FcmTarget::Token(token.into()))
    }

    pub fn to_topic(topic: impl Into<String>) -> Self {
        Self::with_target(FcmTarget::Topic(topic.into()))
    }

    pub fn to_condition(condition: impl Into<String>) -> Self {
        Self::with_target(FcmTarget::Condition(condition.into()))
    }

    pub fn with_target(target: FcmTarget) -> Self {
        Self {
            target,
            ..Self::default()
        }
    }

    pub fn token(&self) -> Option<&str> {
        self.target.as_token()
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
    pub fn image(mut self, image: impl Into<String>) -> Self {
        self.image = Some(image.into());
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

    #[must_use]
    pub fn fcm_options(mut self, options: Value) -> Self {
        self.fcm_options = Some(options);
        self
    }

    #[must_use]
    pub fn analytics_label(mut self, label: impl Into<String>) -> Self {
        let mut map = match self.fcm_options.take() {
            Some(Value::Object(existing)) => existing,
            _ => Map::new(),
        };
        map.insert("analytics_label".to_owned(), Value::String(label.into()));
        self.fcm_options = Some(Value::Object(map));
        self
    }

    #[must_use]
    pub fn validate_only(mut self, validate_only: bool) -> Self {
        self.validate_only = validate_only;
        self
    }

    #[must_use]
    pub fn credential_key(mut self, key: impl Into<String>) -> Self {
        self.credential_key = Some(key.into());
        self
    }

    /// 编码为 `serde_json::Value`，供 `Notification::to_channel` 直接返回。
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("FcmMessage is always JSON serializable")
    }

    /// 组装 FCM HTTP v1 `/messages:send` 请求体（`{"message": { ... }, "validate_only": true}`）。
    pub(super) fn to_wire_body(&self) -> Result<Value, FcmError> {
        wire::to_wire_body(self)
    }
}
