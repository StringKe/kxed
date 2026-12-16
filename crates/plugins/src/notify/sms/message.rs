use super::SmsError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 厂商无关的短信消息载荷；业务侧既可直调 `SmsProvider::send`（同步 OTP），也可经 `Notification::to_channel` 返回 [`Self::to_value`] 交由 `SmsChannel` 异步投递。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmsMessage {
    /// 收件人手机号（推荐 E.164 格式，如 `+14155550100`）。
    pub to: String,
    /// 短信正文；若改用厂商模板发送，可留空并设置 `template_id`。
    #[serde(default)]
    pub text: String,
    /// 可选发件人标识（Sender ID 或短信签名）；省略时由 `SmsChannel::with_default_sender` 补齐。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    /// 可选厂商模板 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
    /// 可选模板变量映射。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub template_params: BTreeMap<String, String>,
    /// 可选幂等键；经 `SmsChannel` 投递且未显式指定时自动填充 `notify-<outbox_id>`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// 可选厂商扩展元数据（如多租户凭据键、通道线路、区域标识等）。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl SmsMessage {
    pub fn new(to: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            to: to.into(),
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn template(to: impl Into<String>, template_id: impl Into<String>) -> Self {
        Self {
            to: to.into(),
            template_id: Some(template_id.into()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn sender(mut self, sender: impl Into<String>) -> Self {
        self.sender = Some(sender.into());
        self
    }

    #[must_use]
    pub fn template_id(mut self, template_id: impl Into<String>) -> Self {
        self.template_id = Some(template_id.into());
        self
    }

    #[must_use]
    pub fn template_param(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.template_params.insert(key.into(), value.into());
        self
    }

    #[must_use]
    pub fn template_params(mut self, params: BTreeMap<String, String>) -> Self {
        self.template_params = params;
        self
    }

    #[must_use]
    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    #[must_use]
    pub fn metadata_entry(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }

    #[must_use]
    pub fn metadata(mut self, metadata: BTreeMap<String, String>) -> Self {
        self.metadata = metadata;
        self
    }

    /// 编码为 `serde_json::Value`，供 `Notification::to_channel` 直接返回。
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("SmsMessage is always JSON serializable")
    }

    /// 校验收件人号码与正文/模板约束，阻断空目标或含控制字符的畸形请求。
    pub fn validate(&self) -> Result<(), SmsError> {
        let to = self.to.trim();
        if to.is_empty() || to.chars().any(char::is_control) {
            return Err(SmsError::InvalidRequest(
                "sms recipient phone number must be non-empty without control characters"
                    .to_owned(),
            ));
        }
        let has_text = !self.text.trim().is_empty();
        let has_template = self
            .template_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty());
        if !has_text && !has_template {
            return Err(SmsError::InvalidRequest(
                "sms message must set either non-empty `text` or `template_id`".to_owned(),
            ));
        }
        if let Some(sender) = self.sender.as_deref() {
            if sender.trim().is_empty() || sender.chars().any(char::is_control) {
                return Err(SmsError::InvalidRequest(
                    "sms `sender` must be non-empty without control characters when provided"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }
}
