use crate::livecell::fly::sso_stateless::StatelessSsoClaims;
use serde::{Deserialize, Serialize};

pub(crate) const MESH_METHOD_SSO_CHECK_REVOCATION: &str = "kxed.sso.check_revocation";
pub(crate) const MESH_TOPIC_SSO_REVOKED: &str = "kxed.sso.revoked";
pub(crate) const MESH_METHOD_SSO_END_SESSION: &str = "kxed.sso.end_session";

/// Spoke 退出时上送的原始 SSO 票据；Hub 验签后只结束票据里的会话。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SsoEndSessionRequest {
    pub ticket: String,
}

/// `ended = false` 表示票据不带会话 ID，Hub 无从定位要结束的会话。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SsoEndSessionResponse {
    pub ended: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SsoCheckRevocationRequest {
    pub user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    pub issued_at: i64,
    pub exp: i64,
}

impl SsoCheckRevocationRequest {
    pub(crate) fn from_claims(claims: &StatelessSsoClaims) -> Self {
        Self {
            user_id: claims.user_id.clone(),
            session_id: claims.session_id.clone(),
            tenant: claims.tenant.clone(),
            issued_at: claims.issued_at,
            exp: claims.exp,
        }
    }

    pub(crate) fn into_claims(self) -> StatelessSsoClaims {
        let mut claims = StatelessSsoClaims::new(self.user_id, self.issued_at, self.exp);
        if let Some(sid) = self.session_id {
            claims = claims.with_session_id(sid);
        }
        if let Some(tenant) = self.tenant {
            claims = claims.with_tenant(tenant);
        }
        claims
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SsoCheckRevocationResponse {
    pub revoked: bool,
    /// 为 `true` 表示该 `session_id` 本身已销毁；为 `false` 表示仅该票据被拒，避免封禁同 `sid` 的重签票据。
    #[serde(default)]
    pub session_revoked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum SsoRevokedEvent {
    SessionRevoked {
        user_id: String,
        session_id: String,
        exp: i64,
    },
    UserRevokedBefore {
        user_id: String,
        revoked_before: i64,
    },
}

/// 吊销结论。`Unavailable` 只在 `fail_closed` 下出现：Hub 失联时拒绝放行，但这不是吊销，调用方不能据此清 Cookie 或跳登录。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RevocationVerdict {
    Active,
    Revoked,
    Unavailable,
}

impl RevocationVerdict {
    pub(super) fn of(revoked: bool) -> Self {
        if revoked {
            Self::Revoked
        } else {
            Self::Active
        }
    }
}
