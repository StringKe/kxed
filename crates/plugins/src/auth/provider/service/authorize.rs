use super::OAuthProviderService;
use crate::auth::provider::crypto::{
    now_unix_secs, parse_scopes, sign_csrf_payload, validate_pkce_challenge,
};
use crate::auth::provider::{
    AuthenticatedSubject, ClientAccessDecision, OAuthAuditKind, OAuthErrorCode, OAuthProviderError,
    StoredClient,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

const CONSENT_CHALLENGE_TTL_SECS: i64 = 300;

/// `/oauth2/authorize` 解析后的授权请求参数。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct AuthorizeRequest {
    #[serde(default)]
    pub response_type: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub redirect_uri: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub nonce: Option<String>,
    #[serde(default)]
    pub code_challenge: Option<String>,
    #[serde(default)]
    pub code_challenge_method: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub max_age: Option<String>,
}

/// 渲染给浏览器同意页的数据载荷（含应用元数据与一次性签名 CSRF 令牌）。
#[derive(Clone, Debug)]
pub struct ConsentPrompt {
    pub client_id: String,
    pub client_name: String,
    pub client_description: Option<String>,
    pub logo_uri: Option<String>,
    pub client_uri: Option<String>,
    pub policy_uri: Option<String>,
    pub subject: String,
    pub scopes: Vec<String>,
    pub csrf_token: String,
}

/// 同意页提交决策。
#[derive(Clone, Debug, Deserialize)]
pub struct ConsentDecision {
    pub csrf_token: String,
    pub decision: String,
}

/// `/oauth2/authorize` 的处理决策结果。
#[derive(Clone, Debug)]
pub enum AuthorizeDecision {
    /// 302 跳转目标 URL（登录页或携带 code/error 的 `redirect_uri`）。
    Redirect(String),
    /// 需要展示同意页给当前已登录用户确认。
    ShowConsent(ConsentPrompt),
    /// 客户端或 `redirect_uri` 不合法：严禁重定向，直接向浏览器展示安全错误页。
    DirectError {
        code: OAuthErrorCode,
        description: String,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) struct ConsentChallenge {
    pub(super) client_id: String,
    pub(super) subject: String,
    pub(super) sid: Option<String>,
    pub(super) redirect_uri: String,
    pub(super) scopes: Vec<String>,
    pub(super) state: Option<String>,
    pub(super) nonce: Option<String>,
    pub(super) code_challenge: String,
    pub(super) expires_at: i64,
}

impl OAuthProviderService {
    /// 处理 `/oauth2/authorize` GET 请求：严格按 OAuth 2.1 + OIDC Core 校验并推进状态机。
    pub async fn handle_authorize(
        &self,
        req: AuthorizeRequest,
        raw_authorize_url: &str,
        subject: Option<AuthenticatedSubject>,
    ) -> Result<AuthorizeDecision, OAuthProviderError> {
        let now = now_unix_secs()?;
        let Some(client) = self.get_client(&req.client_id).await? else {
            return Ok(AuthorizeDecision::DirectError {
                code: OAuthErrorCode::InvalidClient,
                description: "unknown client_id".to_owned(),
            });
        };
        if !client.is_active {
            return Ok(AuthorizeDecision::DirectError {
                code: OAuthErrorCode::UnauthorizedClient,
                description: "client is disabled".to_owned(),
            });
        }
        // RFC 6749 §4.1.2.1：redirect_uri 未登记或不匹配时绝对禁止重定向，防止开放重定向。
        if req.redirect_uri.is_empty() || !client.allows_redirect_uri(&req.redirect_uri) {
            return Ok(AuthorizeDecision::DirectError {
                code: OAuthErrorCode::InvalidRedirectUri,
                description: "redirect_uri does not match any registered URI for this client"
                    .to_owned(),
            });
        }
        if let Err(err) = validate_authorize_params(&client, &req) {
            let (code, desc) = err.rfc_error();
            return Ok(AuthorizeDecision::Redirect(build_error_redirect(
                &req.redirect_uri,
                code,
                desc,
                req.state.as_deref(),
            )));
        }
        let scopes = resolve_requested_scopes(&client, req.scope.as_deref())?;
        let prompt_tokens = parse_scopes(req.prompt.as_deref().unwrap_or_default());
        let has_none = prompt_tokens.iter().any(|p| p == "none");
        let has_login = prompt_tokens.iter().any(|p| p == "login");
        let has_consent = prompt_tokens.iter().any(|p| p == "consent");
        if has_none && (has_login || has_consent) {
            return Ok(AuthorizeDecision::Redirect(build_error_redirect(
                &req.redirect_uri,
                OAuthErrorCode::InvalidRequest,
                "prompt=none cannot be combined with login or consent",
                req.state.as_deref(),
            )));
        }
        let max_age: Option<i64> = match req.max_age.as_deref().filter(|s| !s.is_empty()) {
            Some(raw) => match raw.parse::<i64>() {
                Ok(v) if v >= 0 => Some(v),
                _ => {
                    return Ok(AuthorizeDecision::Redirect(build_error_redirect(
                        &req.redirect_uri,
                        OAuthErrorCode::InvalidRequest,
                        "max_age must be a non-negative integer",
                        req.state.as_deref(),
                    )));
                }
            },
            None => None,
        };
        let needs_login = match &subject {
            None => true,
            Some(sub) => {
                sub.requires_reauth
                    || (!sub.reauthenticated
                        && (has_login
                            || max_age
                                .is_some_and(|limit| now.saturating_sub(sub.auth_time) > limit)))
            }
        };
        if needs_login {
            if has_none {
                return Ok(AuthorizeDecision::Redirect(build_error_redirect(
                    &req.redirect_uri,
                    OAuthErrorCode::LoginRequired,
                    "end-user authentication is required",
                    req.state.as_deref(),
                )));
            }
            let login_url = self
                .subjects
                .login_redirect_url(raw_authorize_url, has_login || max_age.is_some());
            return Ok(AuthorizeDecision::Redirect(login_url));
        }
        let subject = subject.expect("checked Some above");
        if let ClientAccessDecision::Deny {
            description,
            direct_error,
        } = self
            .subjects
            .check_client_access(&subject, &client.client_id, &scopes)
            .await?
        {
            let mut event = self
                .audit_event(OAuthAuditKind::AuthorizeDenied, now)
                .with_client_id(client.client_id.clone())
                .with_subject(subject.subject.clone())
                .with_detail(description.clone())
                .with_metadata("reason", Value::String("client_access_denied".to_owned()));
            if let Some(sid) = &subject.sid {
                event = event.with_sid(sid.clone());
            }
            self.emit_audit(event);
            if direct_error {
                return Ok(AuthorizeDecision::DirectError {
                    code: OAuthErrorCode::AccessDenied,
                    description,
                });
            }
            return Ok(AuthorizeDecision::Redirect(build_error_redirect(
                &req.redirect_uri,
                OAuthErrorCode::AccessDenied,
                &description,
                req.state.as_deref(),
            )));
        }
        let already_consented = if client.skip_consent && !has_consent {
            true
        } else if !has_consent {
            self.store
                .find_consent(&subject.subject, &client.client_id)
                .await?
                .is_some_and(|consent| {
                    scopes
                        .iter()
                        .all(|requested| consent.granted_scopes.iter().any(|g| g == requested))
                })
        } else {
            false
        };
        if !already_consented {
            if has_none {
                return Ok(AuthorizeDecision::Redirect(build_error_redirect(
                    &req.redirect_uri,
                    OAuthErrorCode::ConsentRequired,
                    "end-user consent is required",
                    req.state.as_deref(),
                )));
            }
            let subject_id = subject.subject.clone();
            let challenge = ConsentChallenge {
                client_id: client.client_id.clone(),
                subject: subject.subject,
                sid: subject.sid,
                redirect_uri: req.redirect_uri,
                scopes: scopes.clone(),
                state: req.state,
                nonce: req.nonce,
                code_challenge: req.code_challenge.unwrap_or_default(),
                expires_at: now.saturating_add(CONSENT_CHALLENGE_TTL_SECS),
            };
            let payload = serde_json::to_vec(&challenge)
                .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
            let csrf_token = sign_csrf_payload(self.csrf_secret.as_slice(), &payload);
            return Ok(AuthorizeDecision::ShowConsent(ConsentPrompt {
                client_id: client.client_id,
                client_name: client.client_name,
                client_description: client.description,
                logo_uri: client.logo_uri,
                client_uri: client.client_uri,
                policy_uri: client.policy_uri,
                subject: subject_id,
                scopes,
                csrf_token,
            }));
        }
        let redirect = self
            .issue_authorization_code(
                &client,
                &subject,
                &req.redirect_uri,
                &scopes,
                req.code_challenge.as_deref().unwrap_or_default(),
                req.nonce,
                req.state.as_deref(),
                now,
            )
            .await?;
        Ok(AuthorizeDecision::Redirect(redirect))
    }
}

fn validate_authorize_params(
    client: &StoredClient,
    req: &AuthorizeRequest,
) -> Result<(), OAuthProviderError> {
    if req.response_type != "code" {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::UnsupportedResponseType,
            "only response_type=code is supported (implicit flow is rejected by OAuth 2.1)",
        ));
    }
    if !client.allows_response_type("code") {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::UnauthorizedClient,
            "client is not authorized for response_type=code",
        ));
    }
    let challenge = req.code_challenge.as_deref().ok_or_else(|| {
        OAuthProviderError::protocol(
            OAuthErrorCode::InvalidRequest,
            "PKCE code_challenge is required by OAuth 2.1",
        )
    })?;
    validate_pkce_challenge(challenge, req.code_challenge_method.as_deref())
}

pub(super) fn resolve_requested_scopes(
    client: &StoredClient,
    raw_scope: Option<&str>,
) -> Result<Vec<String>, OAuthProviderError> {
    let requested = parse_scopes(raw_scope.unwrap_or_default());
    if requested.is_empty() {
        return Ok(client.allowed_scopes.clone());
    }
    for scope in &requested {
        if !client.allowed_scopes.iter().any(|allowed| allowed == scope) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidScope,
                format!("scope `{scope}` is not permitted for this client"),
            ));
        }
    }
    Ok(requested)
}

pub(super) fn build_code_redirect(redirect_uri: &str, code: &str, state: Option<&str>) -> String {
    let mut url = Url::parse(redirect_uri).expect("validated redirect_uri");
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("code", code);
        if let Some(state) = state {
            pairs.append_pair("state", state);
        }
    }
    url.to_string()
}

pub(super) fn build_error_redirect(
    redirect_uri: &str,
    code: OAuthErrorCode,
    description: &str,
    state: Option<&str>,
) -> String {
    let mut url = Url::parse(redirect_uri).expect("validated redirect_uri");
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("error", code.as_str());
        pairs.append_pair("error_description", description);
        if let Some(state) = state {
            pairs.append_pair("state", state);
        }
    }
    url.to_string()
}
