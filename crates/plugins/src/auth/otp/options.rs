use crate::auth::otp::OtpFormat;
use std::fmt;
use std::time::{Duration, SystemTime};

/// 单次签发验证码的可选覆盖参数，未设置项继承 [`OtpConfig`](crate::auth::otp::OtpConfig) 默认值。
#[derive(Clone, Debug, Default)]
pub struct OtpIssueOptions {
    pub(crate) ttl: Option<Duration>,
    pub(crate) cooldown: Option<Duration>,
    pub(crate) max_attempts: Option<u32>,
    pub(crate) format: Option<OtpFormat>,
    pub(crate) case_insensitive: bool,
    pub(crate) metadata: Option<serde_json::Value>,
}

impl OtpIssueOptions {
    /// 创建全部沿用 [`OtpConfig`](crate::auth::otp::OtpConfig) 默认值的签发选项。
    pub fn new() -> Self {
        Self::default()
    }

    /// 覆盖本次验证码有效期（允许 `1ms..=24h`）。
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = Some(ttl);
        self
    }

    /// 覆盖本次重发冷却时长（`0s` 表示关闭冷却，允许 `0s..=24h`）。
    pub fn with_cooldown(mut self, cooldown: Duration) -> Self {
        self.cooldown = Some(cooldown);
        self
    }

    /// 覆盖本次允许的最大失败校验次数（允许 `1..=100`）。
    pub fn with_max_attempts(mut self, max_attempts: u32) -> Self {
        self.max_attempts = Some(max_attempts);
        self
    }

    /// 覆盖本次验证码编码格式。
    pub fn with_format(mut self, format: OtpFormat) -> Self {
        self.format = Some(format);
        self
    }

    /// 控制是否启用 ASCII 大小写不敏感匹配；对 [`OtpFormat::UrlToken`] 强制忽略。
    pub fn with_case_insensitive(mut self, enabled: bool) -> Self {
        self.case_insensitive = enabled;
        self
    }

    /// 附带业务透传元数据（序列化后不超过 [`MAX_METADATA_BYTES`](crate::auth::otp::MAX_METADATA_BYTES)）。
    pub fn with_metadata(mut self, metadata: serde_json::Value) -> Self {
        self.metadata = Some(metadata);
        self
    }
}

/// 签发成功返回的验证码凭证（`Debug` 输出自动隐藏明文 `code`）。
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedOtp {
    /// 明文一次性验证码或高熵链接令牌，由调用方负责投递渠道发送。
    pub code: String,
    /// 业务场景标识。
    pub purpose: String,
    /// 目标标识。
    pub target: String,
    /// 签发时刻。
    pub issued_at: SystemTime,
    /// 过期时刻。
    pub expires_at: SystemTime,
    /// 冷却截止时刻。
    pub cooldown_until: SystemTime,
    /// 允许的最大错误尝试次数。
    pub max_attempts: u32,
}

impl fmt::Debug for IssuedOtp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IssuedOtp")
            .field("code", &"[redacted]")
            .field("purpose", &self.purpose)
            .field("target", &self.target)
            .field("issued_at", &self.issued_at)
            .field("expires_at", &self.expires_at)
            .field("cooldown_until", &self.cooldown_until)
            .field("max_attempts", &self.max_attempts)
            .finish()
    }
}

/// 校验成功并原子消费后返回的业务凭证。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtpVerification {
    /// 业务场景标识。
    pub purpose: String,
    /// 目标标识。
    pub target: String,
    /// 签发时附带的业务元数据。
    pub metadata: Option<serde_json::Value>,
    /// 原验证码签发时刻。
    pub issued_at: SystemTime,
}

/// 验证码当前状态快照（绝不包含明文与哈希）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtpStatus {
    /// 业务场景标识。
    pub purpose: String,
    /// 目标标识。
    pub target: String,
    /// 距离有效期的剩余时长；已过期但在冷却内时为零。
    pub remaining_ttl: Duration,
    /// 已消耗的失败尝试次数。
    pub attempts: u32,
    /// 允许的最大尝试次数。
    pub max_attempts: u32,
    /// 剩余可尝试次数。
    pub remaining_attempts: u32,
    /// 距离重发冷却结束的剩余时长；冷却已过时为零。
    pub cooldown_remaining: Duration,
    /// 签发时刻。
    pub issued_at: SystemTime,
    /// 过期时刻。
    pub expires_at: SystemTime,
}
