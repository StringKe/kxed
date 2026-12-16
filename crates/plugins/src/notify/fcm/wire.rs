use super::message::{FcmMessage, FcmTarget};
use super::FcmError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Serialize)]
struct FcmMessageSerialize<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    topic: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    condition: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    data: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    android: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    apns: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    webpush: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fcm_options: Option<&'a Value>,
    #[serde(skip_serializing_if = "is_false")]
    validate_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    credential_key: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FcmMessageDeserialize {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    condition: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    data: BTreeMap<String, String>,
    #[serde(default)]
    android: Option<Value>,
    #[serde(default)]
    apns: Option<Value>,
    #[serde(default)]
    webpush: Option<Value>,
    #[serde(default)]
    fcm_options: Option<Value>,
    #[serde(default)]
    validate_only: bool,
    #[serde(default)]
    credential_key: Option<String>,
}

impl Serialize for FcmMessage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (token, topic, condition) = match &self.target {
            FcmTarget::Token(v) => (Some(v.as_str()), None, None),
            FcmTarget::Topic(v) => (None, Some(v.as_str()), None),
            FcmTarget::Condition(v) => (None, None, Some(v.as_str())),
        };
        FcmMessageSerialize {
            token,
            topic,
            condition,
            title: self.title.as_deref(),
            body: self.body.as_deref(),
            image: self.image.as_deref(),
            data: &self.data,
            android: self.android.as_ref(),
            apns: self.apns.as_ref(),
            webpush: self.webpush.as_ref(),
            fcm_options: self.fcm_options.as_ref(),
            validate_only: self.validate_only,
            credential_key: self.credential_key.as_deref(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FcmMessage {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = FcmMessageDeserialize::deserialize(deserializer)?;
        let target = match (wire.token, wire.topic, wire.condition) {
            (Some(token), None, None) => FcmTarget::Token(token),
            (None, Some(topic), None) => FcmTarget::Topic(topic),
            (None, None, Some(condition)) => FcmTarget::Condition(condition),
            (None, None, None) => {
                return Err(serde::de::Error::custom(
                    "fcm message must specify one of `token`, `topic`, or `condition`",
                ));
            }
            _ => {
                return Err(serde::de::Error::custom(
                    "fcm message must specify only one of `token`, `topic`, or `condition`",
                ));
            }
        };
        Ok(Self {
            target,
            title: wire.title,
            body: wire.body,
            image: wire.image,
            data: wire.data,
            android: wire.android,
            apns: wire.apns,
            webpush: wire.webpush,
            fcm_options: wire.fcm_options,
            validate_only: wire.validate_only,
            credential_key: wire.credential_key,
        })
    }
}

/// 组装 FCM HTTP v1 `/messages:send` 请求体（`{"message": { ... }, "validate_only": true}`）。
pub(super) fn to_wire_body(msg: &FcmMessage) -> Result<Value, FcmError> {
    let mut message = Map::new();
    match &msg.target {
        FcmTarget::Token(raw) => {
            let token = raw.trim();
            if token.is_empty() {
                return Err(FcmError::InvalidRequest(
                    "fcm message device token must be non-empty".to_owned(),
                ));
            }
            message.insert("token".to_owned(), Value::String(token.to_owned()));
        }
        FcmTarget::Topic(raw) => {
            let topic = raw.trim();
            if topic.is_empty()
                || topic.starts_with("/topics/")
                || topic.chars().any(char::is_whitespace)
            {
                return Err(FcmError::InvalidRequest(
                    "fcm message topic must be non-empty without whitespace or `/topics/` prefix"
                        .to_owned(),
                ));
            }
            message.insert("topic".to_owned(), Value::String(topic.to_owned()));
        }
        FcmTarget::Condition(raw) => {
            let condition = raw.trim();
            if condition.is_empty() {
                return Err(FcmError::InvalidRequest(
                    "fcm message condition must be non-empty".to_owned(),
                ));
            }
            message.insert("condition".to_owned(), Value::String(condition.to_owned()));
        }
    }
    if msg.title.is_some() || msg.body.is_some() || msg.image.is_some() {
        let mut notification = Map::new();
        if let Some(title) = &msg.title {
            notification.insert("title".to_owned(), Value::String(title.clone()));
        }
        if let Some(body) = &msg.body {
            notification.insert("body".to_owned(), Value::String(body.clone()));
        }
        if let Some(image) = &msg.image {
            notification.insert("image".to_owned(), Value::String(image.clone()));
        }
        message.insert("notification".to_owned(), Value::Object(notification));
    }
    if !msg.data.is_empty() {
        let data = msg
            .data
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        message.insert("data".to_owned(), Value::Object(data));
    }
    if let Some(android) = &msg.android {
        message.insert("android".to_owned(), android.clone());
    }
    if let Some(apns) = &msg.apns {
        message.insert("apns".to_owned(), apns.clone());
    }
    if let Some(webpush) = &msg.webpush {
        message.insert("webpush".to_owned(), webpush.clone());
    }
    if let Some(fcm_options) = &msg.fcm_options {
        message.insert("fcm_options".to_owned(), fcm_options.clone());
    }
    let mut root = Map::new();
    if msg.validate_only {
        root.insert("validate_only".to_owned(), Value::Bool(true));
    }
    root.insert("message".to_owned(), Value::Object(message));
    Ok(Value::Object(root))
}
