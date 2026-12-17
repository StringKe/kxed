use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// OAuth 2.1 / OIDC 服务端审计事件分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthAuditKind {
    AuthorizeIssued,
    AuthorizeDenied,
    TokenIssued,
    TokenRefreshed,
    TokenReplayDetected,
    TokenRevoked,
    TokenIntrospected,
    ClientRegistered,
    ClientCreated,
    ClientUpdated,
    ClientEnabled,
    ClientDisabled,
    ClientDeleted,
    ClientSecretRotated,
    ClientSecretRevoked,
    ClientGrantRevoked,
    DeviceAuthorized,
    DeviceApproved,
    DeviceDenied,
    LogoutRpInitiated,
    LogoutBackchannelDispatched,
    LogoutBackchannelFailed,
}

impl OAuthAuditKind {
    /// 返回稳定的结构化审计事件名。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthorizeIssued => "oauth_provider.authorize.issued",
            Self::AuthorizeDenied => "oauth_provider.authorize.denied",
            Self::TokenIssued => "oauth_provider.token.issued",
            Self::TokenRefreshed => "oauth_provider.token.refreshed",
            Self::TokenReplayDetected => "oauth_provider.token.replay_detected",
            Self::TokenRevoked => "oauth_provider.token.revoked",
            Self::TokenIntrospected => "oauth_provider.token.introspected",
            Self::ClientRegistered => "oauth_provider.client.registered",
            Self::ClientCreated => "oauth_provider.client.created",
            Self::ClientUpdated => "oauth_provider.client.updated",
            Self::ClientEnabled => "oauth_provider.client.enabled",
            Self::ClientDisabled => "oauth_provider.client.disabled",
            Self::ClientDeleted => "oauth_provider.client.deleted",
            Self::ClientSecretRotated => "oauth_provider.client.secret_rotated",
            Self::ClientSecretRevoked => "oauth_provider.client.secret_revoked",
            Self::ClientGrantRevoked => "oauth_provider.client.grant_revoked",
            Self::DeviceAuthorized => "oauth_provider.device.authorized",
            Self::DeviceApproved => "oauth_provider.device.approved",
            Self::DeviceDenied => "oauth_provider.device.denied",
            Self::LogoutRpInitiated => "oauth_provider.logout.rp_initiated",
            Self::LogoutBackchannelDispatched => "oauth_provider.logout.backchannel_dispatched",
            Self::LogoutBackchannelFailed => "oauth_provider.logout.backchannel_failed",
        }
    }
}

/// 脱敏后的结构化审计事件（严禁携带授权码、令牌、PKCE 明文或客户端密钥原文）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OAuthAuditEvent {
    pub kind: OAuthAuditKind,
    pub client_id: Option<String>,
    pub subject: Option<String>,
    pub sid: Option<String>,
    pub summary: Option<String>,
    pub metadata: BTreeMap<String, Value>,
    pub occurred_at: i64,
}

impl OAuthAuditEvent {
    /// 构造指定类型的审计事件。
    pub fn new(kind: OAuthAuditKind, occurred_at: i64) -> Self {
        Self {
            kind,
            client_id: None,
            subject: None,
            sid: None,
            summary: None,
            metadata: BTreeMap::new(),
            occurred_at,
        }
    }

    /// 附加客户端标识。
    #[must_use]
    pub fn with_client_id(mut self, client_id: impl Into<String>) -> Self {
        self.client_id = Some(client_id.into());
        self
    }

    /// 附加主体标识。
    #[must_use]
    pub fn with_subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// 附加会话标识。
    #[must_use]
    pub fn with_sid(mut self, sid: impl Into<String>) -> Self {
        self.sid = Some(sid.into());
        self
    }

    /// 附加脱敏说明文本。
    #[must_use]
    pub fn with_detail(mut self, text: impl Into<String>) -> Self {
        self.summary = Some(text.into());
        self
    }

    /// 附加结构化扩展字段。
    #[must_use]
    pub fn with_metadata(mut self, key: impl Into<String>, value: Value) -> Self {
        self.metadata.insert(key.into(), value);
        self
    }
}

/// 可插拔的 OAuth 审计事件接收器；应用可桥接至数据库审计表或告警管线。
pub trait OAuthAuditSink: Send + Sync + 'static {
    fn record(&self, event: OAuthAuditEvent);
}

/// 默认基于 `tracing` 的结构化审计输出实现（重放检测与登出投递失败记为 `warn`）。
#[derive(Clone, Copy, Debug, Default)]
pub struct TracingOAuthAuditSink;

impl OAuthAuditSink for TracingOAuthAuditSink {
    fn record(&self, event: OAuthAuditEvent) {
        let name = event.kind.as_str();
        let high_risk = matches!(
            event.kind,
            OAuthAuditKind::TokenReplayDetected | OAuthAuditKind::LogoutBackchannelFailed
        );
        if high_risk {
            tracing::warn!(
                target: "kxed::auth::provider::audit",
                event = name,
                client_id = event.client_id.as_deref().unwrap_or(""),
                subject = event.subject.as_deref().unwrap_or(""),
                sid = event.sid.as_deref().unwrap_or(""),
                error = event.summary.as_deref().unwrap_or(""),
                occurred_at = event.occurred_at,
                "oauth provider security audit event"
            );
        } else {
            tracing::info!(
                target: "kxed::auth::provider::audit",
                event = name,
                client_id = event.client_id.as_deref().unwrap_or(""),
                subject = event.subject.as_deref().unwrap_or(""),
                sid = event.sid.as_deref().unwrap_or(""),
                summary = event.summary.as_deref().unwrap_or(""),
                occurred_at = event.occurred_at,
                "oauth provider audit event"
            );
        }
    }
}
