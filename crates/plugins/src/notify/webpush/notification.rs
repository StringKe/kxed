use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// W3C / Safari 18.4+ Declarative Web Push 规范标识值。
pub const DECLARATIVE_WEBPUSH_VERSION: u16 = 8030;
/// 传统加密 Web Push 载荷的默认 `Content-Type`。
pub const DEFAULT_WEBPUSH_CONTENT_TYPE: &str = "application/octet-stream";
/// Declarative Web Push 要求的 `Content-Type`。
pub const DECLARATIVE_WEBPUSH_CONTENT_TYPE: &str = "application/notification+json";

/// Web Push 通知交互按钮描述。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebPushNotificationAction {
    pub action: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl WebPushNotificationAction {
    pub fn new(action: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            title: title.into(),
            navigate: None,
            icon: None,
        }
    }

    #[must_use]
    pub fn navigate(mut self, navigate: impl Into<String>) -> Self {
        self.navigate = Some(navigate.into());
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// 面向 Service Worker 的结构化展示载荷，供 `WebPushMessage::notification` 序列化投递。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebPushNotification {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renotify: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<WebPushNotificationAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_badge: Option<u64>,
}

impl WebPushNotification {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    #[must_use]
    pub fn navigate(mut self, navigate: impl Into<String>) -> Self {
        self.navigate = Some(navigate.into());
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    #[must_use]
    pub fn badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    #[must_use]
    pub fn image(mut self, image: impl Into<String>) -> Self {
        self.image = Some(image.into());
        self
    }

    #[must_use]
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    #[must_use]
    pub fn renotify(mut self, renotify: bool) -> Self {
        self.renotify = Some(renotify);
        self
    }

    #[must_use]
    pub fn silent(mut self, silent: bool) -> Self {
        self.silent = Some(silent);
        self
    }

    #[must_use]
    pub fn action(mut self, action: WebPushNotificationAction) -> Self {
        self.actions.push(action);
        self
    }

    #[must_use]
    pub fn actions(mut self, actions: Vec<WebPushNotificationAction>) -> Self {
        self.actions = actions;
        self
    }

    #[must_use]
    pub fn data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    #[must_use]
    pub fn app_badge(mut self, count: u64) -> Self {
        self.app_badge = Some(count);
        self
    }

    /// 转换为 Declarative Web Push 通知体，补充必填的 `navigate` 跳转地址。
    pub fn into_declarative(self, navigate: impl Into<String>) -> DeclarativeWebPushNotification {
        DeclarativeWebPushNotification {
            title: self.title,
            navigate: navigate.into(),
            body: self.body,
            icon: self.icon,
            badge: self.badge,
            image: self.image,
            tag: self.tag,
            renotify: self.renotify,
            silent: self.silent,
            actions: self.actions,
            data: self.data,
            app_badge: self.app_badge,
        }
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("WebPushNotification is always JSON serializable")
    }
}

/// Safari 18.4+ / W3C Declarative Web Push 通知体。
/// 调用 [`Self::to_value`] 时按规范包裹 `{"web_push": 8030, "notification": { ... }}`。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclarativeWebPushNotification {
    pub title: String,
    pub navigate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renotify: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<WebPushNotificationAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_badge: Option<u64>,
}

impl DeclarativeWebPushNotification {
    pub fn new(title: impl Into<String>, navigate: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            navigate: navigate.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    #[must_use]
    pub fn badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    #[must_use]
    pub fn image(mut self, image: impl Into<String>) -> Self {
        self.image = Some(image.into());
        self
    }

    #[must_use]
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    #[must_use]
    pub fn renotify(mut self, renotify: bool) -> Self {
        self.renotify = Some(renotify);
        self
    }

    #[must_use]
    pub fn silent(mut self, silent: bool) -> Self {
        self.silent = Some(silent);
        self
    }

    #[must_use]
    pub fn action(mut self, action: WebPushNotificationAction) -> Self {
        self.actions.push(action);
        self
    }

    #[must_use]
    pub fn actions(mut self, actions: Vec<WebPushNotificationAction>) -> Self {
        self.actions = actions;
        self
    }

    #[must_use]
    pub fn data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    #[must_use]
    pub fn app_badge(mut self, count: u64) -> Self {
        self.app_badge = Some(count);
        self
    }

    /// 输出符合 W3C Declarative Web Push（8030）规范的顶层 JSON 载荷。
    pub fn to_value(&self) -> Value {
        json!({
            "web_push": DECLARATIVE_WEBPUSH_VERSION,
            "notification": self,
        })
    }
}
