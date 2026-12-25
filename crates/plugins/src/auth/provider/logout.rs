use super::crypto::now_unix_secs;
use super::{
    BACKCHANNEL_LOGOUT_EVENT, LogoutDeliveryJob, LogoutDeliveryStatus, OAuthAuditKind,
    OAuthProviderError, OAuthProviderService, StoredClient,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Back-Channel Logout 1.0 投递失败退避序列（秒）：立即 -> 5s -> 30s -> 2m -> 10m。
const RETRY_BACKOFF_SECS: &[i64] = &[5, 30, 120, 600];
const MAX_ATTEMPTS: u32 = 5;
const LOGOUT_USER_AGENT: &str = "kxed-oauth-provider/1.0";
/// 单次认领 Back-Channel Logout 投递任务的租约时长（秒），防止多实例并发重复投递。
const LOGOUT_LEASE_SECS: i64 = 60;

/// Back-Channel Logout 重试耗尽标记 `Failed` 时的结构化告警载荷（不含任何令牌原文）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackchannelLogoutFailure {
    pub jti: String,
    pub client_id: String,
    pub backchannel_logout_uri: String,
    pub subject: String,
    pub sid: Option<String>,
    pub attempts: u32,
    pub last_error: String,
    pub occurred_at: i64,
}

/// Back-Channel Logout 重试耗尽永久失败时的告警回调钩子（供宿主接入日志告警、指标或工单）。
pub trait OAuthBackchannelFailureHook: Send + Sync + 'static {
    fn on_failure(&self, failure: BackchannelLogoutFailure);
}

impl<F> OAuthBackchannelFailureHook for F
where
    F: Fn(BackchannelLogoutFailure) + Send + Sync + 'static,
{
    fn on_failure(&self, failure: BackchannelLogoutFailure) {
        self(failure);
    }
}

impl OAuthProviderService {
    /// 为指定主体（及可选单会话 `sid`）向关联客户端入队 Back-Channel Logout 1.0 投递任务。
    /// 支持注入自定义扩展声明（如离职停用场景的 `action: "deactivate"`）。
    pub async fn dispatch_backchannel_logout(
        &self,
        subject: &str,
        sid: Option<&str>,
        extra_claims: Map<String, Value>,
    ) -> Result<usize, OAuthProviderError> {
        let now = now_unix_secs()?;
        let client_ids = self.store.active_clients_for_subject(subject, sid).await?;
        let mut targets = Vec::new();
        for client_id in client_ids {
            if let Some(client) = self.get_client(&client_id).await? {
                if client.is_active {
                    if let Some(uri) = client.backchannel_logout_uri {
                        targets.push((client.client_id, uri));
                    }
                }
            }
        }
        self.enqueue_backchannel_jobs(subject, sid, extra_claims, targets, now)
            .await
    }

    /// 向全部活跃且配置了 `backchannel_logout_uri` 的客户端广播 Back-Channel Logout 1.0 投递任务。
    /// 适用于员工离职、账号锁定、全端强退与跨应用单点退出，避免短效令牌过期清理或后台预绑定导致漏推。
    pub async fn broadcast_backchannel_logout(
        &self,
        subject: &str,
        sid: Option<&str>,
        extra_claims: Map<String, Value>,
    ) -> Result<usize, OAuthProviderError> {
        let now = now_unix_secs()?;
        let mut seen = std::collections::BTreeSet::new();
        let mut targets = Vec::new();
        for client in self.store.list_backchannel_logout_clients().await? {
            if let Some(uri) = client.backchannel_logout_uri {
                if seen.insert(client.client_id.clone()) {
                    targets.push((client.client_id, uri));
                }
            }
        }
        for client_id in self.store.active_clients_for_subject(subject, sid).await? {
            if seen.contains(&client_id) {
                continue;
            }
            if let Some(client) = self.get_client(&client_id).await? {
                if client.is_active {
                    if let Some(uri) = client.backchannel_logout_uri {
                        if seen.insert(client.client_id.clone()) {
                            targets.push((client.client_id, uri));
                        }
                    }
                }
            }
        }
        self.enqueue_backchannel_jobs(subject, sid, extra_claims, targets, now)
            .await
    }

    /// 向单个指定客户端入队 Back-Channel Logout 1.0 投递任务（适用于按应用隔离的角色撤销通知）。
    pub async fn dispatch_backchannel_logout_to_client(
        &self,
        client_id: &str,
        subject: &str,
        sid: Option<&str>,
        extra_claims: Map<String, Value>,
    ) -> Result<usize, OAuthProviderError> {
        let now = now_unix_secs()?;
        let Some(client) = self.get_client(client_id).await? else {
            return Ok(0);
        };
        if !client.is_active {
            return Ok(0);
        }
        let Some(uri) = client.backchannel_logout_uri else {
            return Ok(0);
        };
        self.enqueue_backchannel_jobs(
            subject,
            sid,
            extra_claims,
            vec![(client.client_id, uri)],
            now,
        )
        .await
    }

    async fn enqueue_backchannel_jobs(
        &self,
        subject: &str,
        sid: Option<&str>,
        extra_claims: Map<String, Value>,
        targets: Vec<(String, String)>,
        now: i64,
    ) -> Result<usize, OAuthProviderError> {
        let mut enqueued = 0_usize;
        for (client_id, uri) in targets {
            let job = LogoutDeliveryJob {
                jti: uuid::Uuid::new_v4().to_string(),
                client_id,
                backchannel_logout_uri: uri,
                subject: subject.to_owned(),
                sid: sid.map(str::to_owned),
                extra_claims: extra_claims.clone(),
                status: LogoutDeliveryStatus::Pending,
                attempts: 0,
                next_attempt_at: now,
                last_error: None,
            };
            self.store.enqueue_logout_delivery(job).await?;
            enqueued += 1;
        }
        Ok(enqueued)
    }

    /// 针对单个客户端的一组受影响主体入队 Back-Channel Logout 任务（用于单客户端授权吊销或客户端停用）。
    pub(crate) async fn enqueue_client_backchannel_logouts(
        &self,
        client: &StoredClient,
        subjects: &[String],
        extra_claims: Map<String, Value>,
        now: i64,
    ) -> Result<usize, OAuthProviderError> {
        let Some(uri) = client
            .backchannel_logout_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(0);
        };
        let mut enqueued = 0_usize;
        for subject in subjects {
            let job = LogoutDeliveryJob {
                jti: uuid::Uuid::new_v4().to_string(),
                client_id: client.client_id.clone(),
                backchannel_logout_uri: uri.to_owned(),
                subject: subject.clone(),
                sid: None,
                extra_claims: extra_claims.clone(),
                status: LogoutDeliveryStatus::Pending,
                attempts: 0,
                next_attempt_at: now,
                last_error: None,
            };
            self.store.enqueue_logout_delivery(job).await?;
            enqueued += 1;
        }
        Ok(enqueued)
    }

    /// 签发符合 OpenID Connect Back-Channel Logout 1.0 的 `logout_token`（头部 `typ: "logout+jwt"`，严禁含 `nonce`）。
    pub fn sign_logout_token(
        &self,
        job: &LogoutDeliveryJob,
        now: i64,
    ) -> Result<String, OAuthProviderError> {
        let exp = now.saturating_add(self.config.logout_token_lifetime.as_secs() as i64);
        let mut claims = Map::new();
        for (k, v) in &job.extra_claims {
            if k != "nonce" {
                claims.insert(k.clone(), v.clone());
            }
        }
        claims.insert("iss".to_owned(), Value::String(self.config.issuer.clone()));
        claims.insert("sub".to_owned(), Value::String(job.subject.clone()));
        claims.insert("aud".to_owned(), Value::String(job.client_id.clone()));
        claims.insert("iat".to_owned(), Value::Number(now.into()));
        claims.insert("exp".to_owned(), Value::Number(exp.into()));
        claims.insert("jti".to_owned(), Value::String(job.jti.clone()));
        claims.insert("events".to_owned(), json!({ BACKCHANNEL_LOGOUT_EVENT: {} }));
        if let Some(sid) = &job.sid {
            claims.insert("sid".to_owned(), Value::String(sid.clone()));
        }
        self.keys.sign_jwt("logout+jwt", &claims)
    }

    /// 处理一批到期的 Back-Channel Logout 投递任务（返回本轮成功投递数）；供后台 worker 与测试主动触发。
    pub async fn process_due_logout_deliveries(
        &self,
        limit: usize,
    ) -> Result<usize, OAuthProviderError> {
        let Some(http) = &self.http else {
            return Ok(0);
        };
        let now = now_unix_secs()?;
        let lease_until = now.saturating_add(LOGOUT_LEASE_SECS);
        let jobs = self
            .store
            .claim_due_logout_deliveries(&self.instance_id, now, lease_until, limit)
            .await?;
        let mut delivered = 0_usize;
        for job in jobs {
            let token = self.sign_logout_token(&job, now)?;
            let form = [("logout_token", token.as_str())];
            let sent = http
                .post(&job.backchannel_logout_uri)
                .header("user-agent", LOGOUT_USER_AGENT)
                .form(&form)
                .send()
                .await;
            let next_attempts = job.attempts.saturating_add(1);
            match sent {
                Ok(resp) if resp.status().is_success() => {
                    let updated = self
                        .store
                        .update_logout_delivery(
                            &job.jti,
                            &self.instance_id,
                            LogoutDeliveryStatus::Delivered,
                            next_attempts,
                            now,
                            None,
                        )
                        .await?;
                    if !updated {
                        tracing::warn!(
                            target: "kxed::auth::oauth_provider",
                            jti = %job.jti,
                            lease_owner = %self.instance_id,
                            "back-channel logout lease ownership lost before marking delivered; skipping writeback"
                        );
                        continue;
                    }
                    let mut event = self
                        .audit_event(OAuthAuditKind::LogoutBackchannelDispatched, now)
                        .with_client_id(job.client_id.clone())
                        .with_subject(job.subject.clone());
                    if let Some(sid) = &job.sid {
                        event = event.with_sid(sid.clone());
                    }
                    self.emit_audit(event);
                    delivered += 1;
                }
                outcome => {
                    let err_msg = match outcome {
                        Ok(resp) => format!("HTTP {}", resp.status().as_u16()),
                        Err(err) => err.to_string(),
                    };
                    let (next_status, next_at) = if next_attempts >= MAX_ATTEMPTS {
                        (LogoutDeliveryStatus::Failed, now)
                    } else {
                        let backoff = RETRY_BACKOFF_SECS
                            .get((next_attempts - 1) as usize)
                            .copied()
                            .unwrap_or(600);
                        (LogoutDeliveryStatus::Pending, now.saturating_add(backoff))
                    };
                    let updated = self
                        .store
                        .update_logout_delivery(
                            &job.jti,
                            &self.instance_id,
                            next_status,
                            next_attempts,
                            next_at,
                            Some(&err_msg),
                        )
                        .await?;
                    if !updated {
                        tracing::warn!(
                            target: "kxed::auth::oauth_provider",
                            jti = %job.jti,
                            lease_owner = %self.instance_id,
                            next_status = next_status.as_str(),
                            "back-channel logout lease ownership lost before updating retry state; skipping writeback"
                        );
                        continue;
                    }
                    if next_status == LogoutDeliveryStatus::Failed {
                        tracing::error!(
                            target: "kxed::auth::oauth_provider",
                            event = "oidc_backchannel_logout_failed",
                            jti = %job.jti,
                            client_id = %job.client_id,
                            subject = %job.subject,
                            sid = ?job.sid,
                            attempts = next_attempts,
                            error = %err_msg,
                            "OIDC back-channel logout delivery permanently failed after max attempts"
                        );
                        if let Some(hook) = &self.backchannel_failure_hook {
                            hook.on_failure(BackchannelLogoutFailure {
                                jti: job.jti.clone(),
                                client_id: job.client_id.clone(),
                                backchannel_logout_uri: job.backchannel_logout_uri.clone(),
                                subject: job.subject.clone(),
                                sid: job.sid.clone(),
                                attempts: next_attempts,
                                last_error: err_msg.clone(),
                                occurred_at: now,
                            });
                        }
                        self.emit_audit(
                            self.audit_event(OAuthAuditKind::LogoutBackchannelFailed, now)
                                .with_client_id(job.client_id)
                                .with_subject(job.subject)
                                .with_detail(err_msg),
                        );
                    }
                }
            }
        }
        Ok(delivered)
    }
}
