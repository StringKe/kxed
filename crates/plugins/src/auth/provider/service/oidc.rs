use super::OAuthProviderService;
use crate::auth::provider::crypto::{
    compute_at_hash, now_unix_secs, parse_scopes, sign_csrf_payload, verify_csrf_payload,
};
use crate::auth::provider::{
    AuthenticatedSubject, OAuthAuditKind, OAuthErrorCode, OAuthProviderError, StoredClient,
    StoredTokenKind, SubjectClaims,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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
    /// 未携带有效 `id_token_hint`：返回带一次性 CSRF 令牌的确认页防跨站登出。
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
    /// 签发标准 OIDC ID Token（含 `iss`/`sub`/`aud`/`exp`/`iat`/`auth_time`/`nonce`/`sid`/`acr`/`amr`/`at_hash`/`tid` 与按 scope 裁剪的用户声明）。
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn sign_id_token(
        &self,
        client: &StoredClient,
        subject: &str,
        sid: Option<&str>,
        scopes: &[String],
        nonce: Option<&str>,
        auth_time: i64,
        acr: Option<&str>,
        amr: &[String],
        tenant: Option<&str>,
        access_token: &str,
        now: i64,
    ) -> Result<String, OAuthProviderError> {
        let profile = self
            .subjects
            .load_subject_claims(subject, scopes, &client.client_id)
            .await?
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::AccessDenied,
                    "subject is disabled or no longer active",
                )
            })?;
        let filtered = profile.filtered_by_scopes(scopes);
        let mut claims = match serde_json::to_value(&filtered)
            .map_err(|err| OAuthProviderError::internal(err.to_string()))?
        {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        let exp = now.saturating_add(self.config.id_token_lifetime.as_secs() as i64);
        claims.insert("iss".to_owned(), Value::String(self.config.issuer.clone()));
        claims.insert("sub".to_owned(), Value::String(subject.to_owned()));
        claims.insert("aud".to_owned(), Value::String(client.client_id.clone()));
        claims.insert("exp".to_owned(), Value::Number(exp.into()));
        claims.insert("iat".to_owned(), Value::Number(now.into()));
        claims.insert("auth_time".to_owned(), Value::Number(auth_time.into()));
        claims.insert(
            "at_hash".to_owned(),
            Value::String(compute_at_hash(access_token)),
        );
        if let Some(nonce) = nonce.filter(|n| !n.is_empty()) {
            claims.insert("nonce".to_owned(), Value::String(nonce.to_owned()));
        }
        if let Some(sid) = sid.filter(|s| !s.is_empty()) {
            claims.insert("sid".to_owned(), Value::String(sid.to_owned()));
        }
        if let Some(acr) = acr.filter(|a| !a.is_empty()) {
            claims.insert("acr".to_owned(), Value::String(acr.to_owned()));
        }
        if !amr.is_empty() {
            claims.insert(
                "amr".to_owned(),
                Value::Array(amr.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(tid) = tenant.filter(|t| !t.is_empty()) {
            claims.insert("tid".to_owned(), Value::String(tid.to_owned()));
        }
        self.keys.sign_jwt("JWT", &claims)
    }

    /// 处理 `/oauth2/userinfo`：校验含 `openid` scope 的有效 Access Token，并实时拉取最新主体声明。
    pub async fn handle_userinfo(
        &self,
        bearer_token: &str,
    ) -> Result<SubjectClaims, OAuthProviderError> {
        let now = now_unix_secs()?;
        let lookup_hash = self.resolve_token_lookup_hash(bearer_token);
        let stored = self
            .store
            .find_token(&lookup_hash)
            .await?
            .filter(|t| t.token_kind != StoredTokenKind::Refresh && t.is_active(now))
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "access token is missing, expired, or revoked",
                )
            })?;
        let scopes = parse_scopes(&stored.scope);
        if !scopes.iter().any(|s| s == "openid") {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InsufficientScope,
                "openid scope is required for userinfo endpoint",
            ));
        }
        let subject = stored.subject.as_deref().ok_or_else(|| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "client credentials token cannot access userinfo",
            )
        })?;
        let claims = self
            .subjects
            .load_subject_claims(subject, &scopes, &stored.client_id)
            .await?
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "subject is disabled or inactive",
                )
            })?;
        Ok(claims.filtered_by_scopes(&scopes))
    }

    /// 处理 `/oauth2/logout`（RP-Initiated Logout 1.0）：校验 `id_token_hint` 与精确匹配的 `post_logout_redirect_uri`。
    pub async fn handle_logout(
        &self,
        req: LogoutRequest,
        session: Option<AuthenticatedSubject>,
        is_post_confirmed: bool,
    ) -> Result<LogoutResolution, OAuthProviderError> {
        let now = now_unix_secs()?;
        let verified_hint = match req.id_token_hint.as_deref().filter(|s| !s.is_empty()) {
            Some(hint) => {
                // OIDC RP-Initiated Logout 1.0 允许 id_token_hint 已过期，但签名与 iss 必须合法。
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
                if let Some(cid) = req.client_id.as_deref().filter(|s| !s.is_empty()) {
                    if !claims.aud.contains(cid) {
                        return Err(OAuthProviderError::protocol(
                            OAuthErrorCode::InvalidRequest,
                            "client_id does not match id_token_hint aud",
                        ));
                    }
                }
                Some(claims)
            }
            None => None,
        };
        let target_client_id = req
            .client_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| verified_hint.as_ref().and_then(|h| h.aud.first()));
        let redirect_to = match req
            .post_logout_redirect_uri
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            Some(uri) => {
                let cid = target_client_id.ok_or_else(|| {
                    OAuthProviderError::protocol(
                        OAuthErrorCode::InvalidRequest,
                        "post_logout_redirect_uri requires id_token_hint or client_id",
                    )
                })?;
                let client = self.store.find_client(cid).await?.ok_or_else(|| {
                    OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "unknown client")
                })?;
                if !client.allows_post_logout_redirect_uri(uri) {
                    return Err(OAuthProviderError::protocol(
                        OAuthErrorCode::InvalidRedirectUri,
                        "post_logout_redirect_uri is not registered for this client",
                    ));
                }
                Some(append_state(uri, req.state.as_deref()))
            }
            None => None,
        };
        let (subject, sid) = match (&verified_hint, &session) {
            (Some(hint), _) => (
                Some(hint.sub.clone()),
                hint.sid
                    .clone()
                    .or_else(|| session.as_ref().and_then(|s| s.sid.clone())),
            ),
            (None, Some(sess)) => (Some(sess.subject.clone()), sess.sid.clone()),
            (None, None) => (None, None),
        };
        if verified_hint.is_none() && !is_post_confirmed {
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
        let (final_sub, final_sid, final_redirect) = if is_post_confirmed && verified_hint.is_none()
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
