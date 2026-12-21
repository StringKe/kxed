use super::authorize::resolve_requested_scopes;
use super::manage::ClientCredentials;
use super::token::{IssueBundleParams, TokenRequest};
use super::OAuthProviderService;
use crate::auth::provider::crypto::{
    generate_device_code, generate_user_code, hash_secret, normalize_user_code, now_unix_secs,
    parse_scopes, sign_csrf_payload, verify_csrf_payload,
};
use crate::auth::provider::{
    AuthenticatedSubject, ClientAccessDecision, DeviceAuthorizationResponse, DeviceCodeStatus,
    DevicePollResult, OAuthAuditKind, OAuthErrorCode, OAuthProviderError, StoredDeviceCode,
    TokenIssueResponse, GRANT_DEVICE_CODE, GRANT_REFRESH_TOKEN,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

const DEVICE_CSRF_TTL_SECS: i64 = 300;

/// RFC 8628 `/oauth2/device_authorization` 表单请求。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DeviceAuthorizeRequest {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

/// 设备确认页结果状态。
#[derive(Clone, Debug)]
pub enum DeviceVerifyOutcome {
    Approved { client_name: String },
    Denied { client_name: String },
    InvalidOrExpired,
}

#[derive(Serialize, Deserialize)]
struct DeviceCsrfPayload {
    subject: String,
    expires_at: i64,
}

impl OAuthProviderService {
    /// RFC 8628 §3.1：签发 `device_code` 与去混淆 `user_code`，返回验证地址与轮询间隔。
    pub async fn handle_device_authorization(
        &self,
        creds: ClientCredentials,
        req: DeviceAuthorizeRequest,
    ) -> Result<DeviceAuthorizationResponse, OAuthProviderError> {
        let now = now_unix_secs()?;
        let client = self
            .authenticate_client(
                creds,
                req.client_id.as_deref(),
                req.client_secret.as_deref(),
                false,
            )
            .await?;
        if !client.allows_grant_type(GRANT_DEVICE_CODE) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::UnauthorizedClient,
                "client is not authorized for device_code grant",
            ));
        }
        let scopes = resolve_requested_scopes(&client, req.scope.as_deref())?;
        let device_code = generate_device_code()?;
        let user_code = generate_user_code()?;
        let normalized_user = normalize_user_code(&user_code);
        let expires_in = self.config.device_code_lifetime.as_secs() as i64;
        let interval = self.config.device_poll_interval.as_secs().max(1);
        let record = StoredDeviceCode {
            device_code_hash: hash_secret(&device_code),
            user_code_hash: hash_secret(&normalized_user),
            client_id: client.client_id.clone(),
            scope: scopes.join(" "),
            status: DeviceCodeStatus::Pending,
            subject: None,
            sid: None,
            auth_time: None,
            acr: None,
            amr: Vec::new(),
            tenant: None,
            interval_secs: interval,
            last_polled_at: None,
            expires_at: now.saturating_add(expires_in),
            consumed_at: None,
        };
        self.store.save_device_code(record).await?;
        self.emit_audit(
            self.audit_event(OAuthAuditKind::DeviceAuthorized, now)
                .with_client_id(client.client_id),
        );
        let iss = self.config.issuer.trim_end_matches('/');
        let prefix = self.config.path_prefix.trim_end_matches('/');
        let verification_uri = format!("{iss}{prefix}/device");
        let mut complete = Url::parse(&verification_uri)
            .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
        complete
            .query_pairs_mut()
            .append_pair("user_code", &user_code);
        Ok(DeviceAuthorizationResponse {
            device_code,
            user_code,
            verification_uri,
            verification_uri_complete: complete.to_string(),
            expires_in,
            interval,
        })
    }

    /// 为设备确认页签发绑定当前主体的防 CSRF 令牌。
    pub fn issue_device_csrf(&self, subject: &str) -> Result<String, OAuthProviderError> {
        let now = now_unix_secs()?;
        let payload = DeviceCsrfPayload {
            subject: subject.to_owned(),
            expires_at: now.saturating_add(DEVICE_CSRF_TTL_SECS),
        };
        let bytes = serde_json::to_vec(&payload)
            .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
        Ok(sign_csrf_payload(self.csrf_secret.as_slice(), &bytes))
    }

    /// 处理用户提交的设备码批准或拒绝请求（校验 CSRF、原子转换状态）。
    pub async fn handle_device_verification(
        &self,
        subject: &AuthenticatedSubject,
        csrf_token: &str,
        raw_user_code: &str,
        decision: &str,
    ) -> Result<DeviceVerifyOutcome, OAuthProviderError> {
        let now = now_unix_secs()?;
        let bytes = verify_csrf_payload(self.csrf_secret.as_slice(), csrf_token)?;
        let parsed: DeviceCsrfPayload = serde_json::from_slice(&bytes).map_err(|_| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidRequest, "invalid device CSRF")
        })?;
        if parsed.expires_at <= now || parsed.subject != subject.subject {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::AccessDenied,
                "device confirmation CSRF expired or subject mismatch",
            ));
        }
        let normalized = normalize_user_code(raw_user_code);
        if normalized.is_empty() {
            return Ok(DeviceVerifyOutcome::InvalidOrExpired);
        }
        let user_code_hash = hash_secret(&normalized);
        let Some(device) = self.store.find_device_by_user_code(&user_code_hash).await? else {
            return Ok(DeviceVerifyOutcome::InvalidOrExpired);
        };
        if device.status != DeviceCodeStatus::Pending || device.expires_at <= now {
            return Ok(DeviceVerifyOutcome::InvalidOrExpired);
        }
        let client_name = self
            .store
            .find_client(&device.client_id)
            .await?
            .map(|c| c.client_name)
            .unwrap_or_else(|| device.client_id.clone());
        if decision == "approve" {
            let scopes = parse_scopes(&device.scope);
            if let ClientAccessDecision::Deny { description, .. } = self
                .subjects
                .check_client_access(subject, &device.client_id, &scopes)
                .await?
            {
                let _ = self.store.deny_device_code(&user_code_hash, now).await;
                let mut event = self
                    .audit_event(OAuthAuditKind::DeviceDenied, now)
                    .with_client_id(device.client_id)
                    .with_subject(subject.subject.clone())
                    .with_detail(description.clone())
                    .with_metadata("reason", Value::String("client_access_denied".to_owned()));
                if let Some(sid) = &subject.sid {
                    event = event.with_sid(sid.clone());
                }
                self.emit_audit(event);
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::AccessDenied,
                    description,
                ));
            }
            let ok = self
                .store
                .approve_device_code(
                    &user_code_hash,
                    &subject.subject,
                    subject.sid.as_deref(),
                    subject.auth_time,
                    subject.acr.as_deref(),
                    subject.amr.clone(),
                    subject.tenant.as_deref(),
                    now,
                )
                .await?;
            if !ok {
                return Ok(DeviceVerifyOutcome::InvalidOrExpired);
            }
            self.emit_audit(
                self.audit_event(OAuthAuditKind::DeviceApproved, now)
                    .with_client_id(device.client_id)
                    .with_subject(subject.subject.clone()),
            );
            Ok(DeviceVerifyOutcome::Approved { client_name })
        } else {
            let ok = self.store.deny_device_code(&user_code_hash, now).await?;
            if !ok {
                return Ok(DeviceVerifyOutcome::InvalidOrExpired);
            }
            self.emit_audit(
                self.audit_event(OAuthAuditKind::DeviceDenied, now)
                    .with_client_id(device.client_id)
                    .with_subject(subject.subject.clone()),
            );
            Ok(DeviceVerifyOutcome::Denied { client_name })
        }
    }

    /// RFC 8628 §3.4：客户端使用 `device_code` 轮询换取令牌（支持 `authorization_pending`、`slow_down`、`access_denied`、`expired_token`）。
    pub(super) async fn exchange_device_code(
        &self,
        creds: ClientCredentials,
        req: TokenRequest,
    ) -> Result<TokenIssueResponse, OAuthProviderError> {
        let now = now_unix_secs()?;
        let client = self
            .authenticate_client(
                creds,
                req.client_id.as_deref(),
                req.client_secret.as_deref(),
                false,
            )
            .await?;
        if !client.allows_grant_type(GRANT_DEVICE_CODE) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::UnauthorizedClient,
                "client is not authorized for device_code grant",
            ));
        }
        let raw_device_code = req
            .device_code
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidRequest,
                    "missing device_code parameter",
                )
            })?;
        let hash = hash_secret(raw_device_code);
        let approved = match self
            .store
            .poll_device_code(&hash, &client.client_id, now)
            .await?
        {
            DevicePollResult::Approved(dev) => *dev,
            DevicePollResult::Pending => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::AuthorizationPending,
                    "the authorization request is still pending",
                ));
            }
            DevicePollResult::SlowDown { next_interval_secs } => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::SlowDown,
                    format!("polling too frequently; increase interval to {next_interval_secs}s"),
                ));
            }
            DevicePollResult::Denied => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::AccessDenied,
                    "the end-user denied the device authorization request",
                ));
            }
            DevicePollResult::Expired => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::ExpiredToken,
                    "the device_code has expired or already been used",
                ));
            }
            DevicePollResult::NotFound => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidGrant,
                    "invalid device_code",
                ));
            }
        };
        let scopes = parse_scopes(&approved.scope);
        let issue_refresh = client.allows_grant_type(GRANT_REFRESH_TOKEN)
            && scopes.iter().any(|s| s == "offline_access");
        let response = self
            .issue_token_bundle(IssueBundleParams {
                client: &client,
                grant_id: uuid::Uuid::new_v4().to_string(),
                family_id: uuid::Uuid::new_v4().to_string(),
                parent_refresh_hash: None,
                subject: approved.subject.clone(),
                sid: approved.sid,
                scopes,
                nonce: None,
                auth_time: approved.auth_time,
                acr: approved.acr,
                amr: approved.amr,
                tenant: approved.tenant,
                issue_refresh,
                now,
            })
            .await?;
        let mut event = self
            .audit_event(OAuthAuditKind::TokenIssued, now)
            .with_client_id(client.client_id);
        if let Some(sub) = approved.subject {
            event = event.with_subject(sub);
        }
        self.emit_audit(event);
        Ok(response)
    }
}
