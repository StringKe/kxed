use super::OAuthProviderService;
use crate::auth::provider::crypto::{now_unix_secs, sign_csrf_payload, verify_csrf_payload};
use crate::auth::provider::{
    AuthenticatedSubject, OAuthAuditKind, OAuthErrorCode, OAuthProviderError,
};
use serde::{Deserialize, Serialize};
use serde_json::Map;
use url::Url;

const LOGOUT_CONFIRM_TTL_SECS: i64 = 300;

/// `/oauth2/logout` RP-Initiated Logout 1.0 请求参数。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct LogoutRequest {
    #[serde(default)]
    pub id_token_hint: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub post_logout_redirect_uri: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub csrf_token: Option<String>,
}

/// RP-Initiated Logout 处理结果。
#[derive(Clone, Debug)]
pub enum LogoutResolution {
    /// 已结束会话并派发 Back-Channel Logout；可选 302 跳回校验通过的 `post_logout_redirect_uri`。
    Completed {
        subject: Option<String>,
        sid: Option<String>,
        redirect_to: Option<String>,
    },
    /// 未携带匹配当前会话的有效 `id_token_hint`：返回带一次性 CSRF 令牌的确认页防跨站登出。
    RequireConfirmation {
        csrf_token: String,
        post_logout_redirect_uri: Option<String>,
        state: Option<String>,
    },
}

#[derive(Deserialize)]
struct IdTokenHintClaims {
    iss: String,
    sub: String,
    #[serde(default)]
    aud: AudClaim,
    #[serde(default)]
    sid: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(untagged)]
enum AudClaim {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}

impl AudClaim {
    fn first(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::One(s) => Some(s.as_str()),
            Self::Many(list) => list.first().map(String::as_str),
        }
    }

    fn contains(&self, client_id: &str) -> bool {
        match self {
            Self::None => false,
            Self::One(s) => s == client_id,
            Self::Many(list) => list.iter().any(|item| item == client_id),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct LogoutCsrfPayload {
    subject: Option<String>,
    sid: Option<String>,
    post_logout_redirect_uri: Option<String>,
    state: Option<String>,
    expires_at: i64,
}

impl OAuthProviderService {
    /// 处理 `/oauth2/logout`（RP-Initiated Logout 1.0）：校验 `id_token_hint`、`post_logout_redirect_uri` 与会话绑定 CSRF。
    pub async fn handle_logout(
        &self,
        req: LogoutRequest,
        session: Option<AuthenticatedSubject>,
        is_post_confirmed: bool,
    ) -> Result<LogoutResolution, OAuthProviderError> {
        let now = now_unix_secs()?;
        let raw_redirect = req
            .post_logout_redirect_uri
            .as_deref()
            .filter(|s| !s.is_empty());
        let raw_client_id = req.client_id.as_deref().filter(|s| !s.is_empty());
        let verified_hint = match req.id_token_hint.as_deref().filter(|s| !s.is_empty()) {
            Some(hint) => match self.verify_id_token_hint(hint, raw_client_id) {
                Ok(claims) => Some(claims),
                Err(err) if raw_redirect.is_some() || is_post_confirmed => return Err(err),
                Err(_) => None,
            },
            None => None,
        };
        let hint_matches_session = match (&verified_hint, &session) {
            (Some(hint), Some(sess)) => hint.sub == sess.subject,
            (Some(_), None) => true,
            (None, _) => false,
        };
        let effective_hint = hint_matches_session
            .then_some(verified_hint.as_ref())
            .flatten();
        let target_client_id = raw_client_id.or_else(|| effective_hint.and_then(|h| h.aud.first()));
        let redirect_to = match raw_redirect {
            Some(uri) if verified_hint.is_some() && !hint_matches_session => {
                // 跨主体 hint 先做白名单校验，防止未注册 URI 静默通过；随后确认页不沿用陌生人重定向。
                let cid = raw_client_id
                    .or_else(|| verified_hint.as_ref().and_then(|h| h.aud.first()))
                    .ok_or_else(|| {
                        OAuthProviderError::protocol(
                            OAuthErrorCode::InvalidRequest,
                            "post_logout_redirect_uri requires id_token_hint or client_id",
                        )
                    })?;
                self.ensure_post_logout_redirect_allowed(cid, uri).await?;
                None
            }
            Some(uri) => {
                let cid = target_client_id.ok_or_else(|| {
                    OAuthProviderError::protocol(
                        OAuthErrorCode::InvalidRequest,
                        "post_logout_redirect_uri requires id_token_hint or client_id",
                    )
                })?;
                self.ensure_post_logout_redirect_allowed(cid, uri).await?;
                Some(append_state(uri, req.state.as_deref()))
            }
            None => None,
        };
        let (subject, sid) = match (effective_hint, &session) {
            (Some(hint), _) => (
                Some(hint.sub.clone()),
                hint.sid
                    .clone()
                    .or_else(|| session.as_ref().and_then(|s| s.sid.clone())),
            ),
            (None, Some(sess)) => (Some(sess.subject.clone()), sess.sid.clone()),
            (None, None) => (None, None),
        };
        if effective_hint.is_none() && !is_post_confirmed {
            let payload = LogoutCsrfPayload {
                subject,
                sid,
                post_logout_redirect_uri: redirect_to.clone(),
                state: req.state.clone(),
                expires_at: now.saturating_add(LOGOUT_CONFIRM_TTL_SECS),
            };
            let bytes = serde_json::to_vec(&payload)
                .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
            let csrf_token = sign_csrf_payload(self.csrf_secret.as_slice(), &bytes);
            return Ok(LogoutResolution::RequireConfirmation {
                csrf_token,
                post_logout_redirect_uri: redirect_to,
                state: req.state,
            });
        }
        let (final_sub, final_sid, final_redirect) = if is_post_confirmed
            && effective_hint.is_none()
        {
            let token = req.csrf_token.as_deref().ok_or_else(|| {
                OAuthProviderError::protocol(OAuthErrorCode::AccessDenied, "missing CSRF token")
            })?;
            let bytes = verify_csrf_payload(self.csrf_secret.as_slice(), token)?;
            let parsed: LogoutCsrfPayload = serde_json::from_slice(&bytes).map_err(|_| {
                OAuthProviderError::protocol(OAuthErrorCode::InvalidRequest, "invalid logout CSRF")
            })?;
            if parsed.expires_at <= now {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::AccessDenied,
                    "logout confirmation expired",
                ));
            }
            let current_sub = session.as_ref().map(|s| s.subject.as_str());
            let current_sid = session.as_ref().and_then(|s| s.sid.as_deref());
            if parsed.subject.as_deref() != current_sub || parsed.sid.as_deref() != current_sid {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::AccessDenied,
                    "logout CSRF token does not match current session",
                ));
            }
            (parsed.subject, parsed.sid, parsed.post_logout_redirect_uri)
        } else {
            (subject, sid, redirect_to)
        };
        if let Some(sub) = &final_sub {
            let _ = self
                .broadcast_backchannel_logout(sub, final_sid.as_deref(), Map::new())
                .await?;
            let mut event = self
                .audit_event(OAuthAuditKind::LogoutRpInitiated, now)
                .with_subject(sub.clone());
            if let Some(sid) = &final_sid {
                event = event.with_sid(sid.clone());
            }
            self.emit_audit(event);
        }
        Ok(LogoutResolution::Completed {
            subject: final_sub,
            sid: final_sid,
            redirect_to: final_redirect,
        })
    }

    fn verify_id_token_hint(
        &self,
        hint: &str,
        client_id: Option<&str>,
    ) -> Result<IdTokenHintClaims, OAuthProviderError> {
        // OIDC RP-Initiated Logout 1.0 允许 id_token_hint 已过期，但签名、iss 与 client_id 必须合法。
        let (_, claims) = self
            .keys
            .verifying_set()
            .verify_jwt::<IdTokenHintClaims>(hint, Some("JWT"))
            .map_err(|_| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidRequest,
                    "invalid id_token_hint signature",
                )
            })?;
        if claims.iss != self.config.issuer {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "id_token_hint issuer mismatch",
            ));
        }
        if let Some(cid) = client_id {
            if !claims.aud.contains(cid) {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidRequest,
                    "client_id does not match id_token_hint aud",
                ));
            }
        }
        Ok(claims)
    }

    async fn ensure_post_logout_redirect_allowed(
        &self,
        client_id: &str,
        uri: &str,
    ) -> Result<(), OAuthProviderError> {
        let client = self.store.find_client(client_id).await?.ok_or_else(|| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "unknown client")
        })?;
        if !client.allows_post_logout_redirect_uri(uri) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRedirectUri,
                "post_logout_redirect_uri is not registered for this client",
            ));
        }
        Ok(())
    }
}

fn append_state(uri: &str, state: Option<&str>) -> String {
    let Some(state) = state.filter(|s| !s.is_empty()) else {
        return uri.to_owned();
    };
    let Ok(mut url) = Url::parse(uri) else {
        return uri.to_owned();
    };
    url.query_pairs_mut().append_pair("state", state);
    url.to_string()
}
