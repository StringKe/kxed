use super::client_validate::{
    clean_list, extract_http_origin, opt_trimmed, secret_prefix, validate_client_fields,
    validate_client_id,
};
use super::OAuthProviderService;
use crate::auth::provider::crypto::{generate_token, hash_secret, now_unix_secs};
use crate::auth::provider::{
    AccessTokenFormat, OAuthAuditKind, OAuthClientType, OAuthErrorCode, OAuthProviderError,
    StoredClient, StoredClientSecret,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// 创建 OAuth 客户端输入参数（对应后台控制台「新建客户端」）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CreateClientInput {
    pub client_id: Option<String>,
    pub client_name: String,
    pub description: Option<String>,
    pub logo_uri: Option<String>,
    pub client_uri: Option<String>,
    pub policy_uri: Option<String>,
    pub client_type: OAuthClientType,
    pub grant_types: Vec<String>,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub backchannel_logout_uri: Option<String>,
    pub allowed_scopes: Vec<String>,
    pub allowed_claims: Vec<String>,
    pub allowed_app_roles: Vec<String>,
    pub audiences: Vec<String>,
    pub skip_consent: bool,
    pub access_token_format: Option<AccessTokenFormat>,
    pub initial_secret_override: Option<String>,
}

/// 更新 OAuth 客户端配置输入参数。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateClientInput {
    pub client_name: String,
    pub description: Option<String>,
    pub logo_uri: Option<String>,
    pub client_uri: Option<String>,
    pub policy_uri: Option<String>,
    pub client_type: OAuthClientType,
    pub grant_types: Vec<String>,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub backchannel_logout_uri: Option<String>,
    pub allowed_scopes: Vec<String>,
    pub allowed_claims: Vec<String>,
    pub allowed_app_roles: Vec<String>,
    pub audiences: Vec<String>,
    pub skip_consent: bool,
    pub access_token_format: Option<AccessTokenFormat>,
}

/// 创建客户端返回结果；机密客户端的 `client_secret` 明文仅此一次返回。
#[derive(Clone, Debug)]
pub struct CreatedClientResult {
    pub client: StoredClient,
    pub client_secret: Option<String>,
    pub secret_id: Option<String>,
}

impl OAuthProviderService {
    /// 读取客户端（优先命中按 `client_id` 粒度的热缓存，未命中则回源存储）。
    pub async fn get_client(
        &self,
        client_id: &str,
    ) -> Result<Option<StoredClient>, OAuthProviderError> {
        if let Some(cached) = self.client_cache.get(client_id) {
            return Ok(cached);
        }
        let fetched = self.store.find_client(client_id).await?;
        self.client_cache.put(client_id, fetched.clone());
        Ok(fetched)
    }

    /// 强制按 `client_id` 从存储重新加载并刷新热缓存（无需重启）。
    pub async fn reload_client(
        &self,
        client_id: &str,
    ) -> Result<Option<StoredClient>, OAuthProviderError> {
        self.client_cache.invalidate(client_id);
        let fetched = self.store.find_client(client_id).await?;
        self.client_cache.put(client_id, fetched.clone());
        Ok(fetched)
    }

    /// 清空全部客户端热缓存，促使后续请求立即回源刷新。
    pub fn invalidate_client_cache(&self) {
        self.client_cache.invalidate_all();
    }

    /// 列出全部客户端（直连持久化存储以保证管理台视图实时准确）。
    pub async fn list_clients(&self) -> Result<Vec<StoredClient>, OAuthProviderError> {
        self.store.list_clients().await
    }

    /// 返回当前全部活跃客户端的回调与登出回跳精确 Origin 列表（走热缓存，供动态 CSP `form-action` 使用）。
    pub async fn active_redirect_origins(&self) -> Result<Vec<String>, OAuthProviderError> {
        let active = if let Some(cached) = self.client_cache.get_active_list() {
            cached
        } else {
            let list: Vec<StoredClient> = self
                .store
                .list_clients()
                .await?
                .into_iter()
                .filter(|c| c.is_active)
                .collect();
            self.client_cache.put_active_list(list.clone());
            list
        };
        let mut origins = BTreeSet::new();
        for client in &active {
            for raw in client
                .redirect_uris
                .iter()
                .chain(client.post_logout_redirect_uris.iter())
            {
                if let Some(origin) = extract_http_origin(raw) {
                    origins.insert(origin);
                }
            }
        }
        Ok(origins.into_iter().collect())
    }

    /// 动态创建新 OAuth 客户端：校验元数据与 URI，机密客户端生成只存哈希的一次性密钥，并立即热生效。
    pub async fn create_client(
        &self,
        input: CreateClientInput,
    ) -> Result<CreatedClientResult, OAuthProviderError> {
        let now = now_unix_secs()?;
        let client_id = match input
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(custom) => {
                validate_client_id(custom)?;
                custom.to_owned()
            }
            None => generate_token("kxc_")?,
        };
        if self.store.find_client(&client_id).await?.is_some() {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClientMetadata,
                format!("client_id `{client_id}` already exists"),
            ));
        }
        let validated = validate_client_fields(
            &input.client_name,
            input.client_type,
            &input.grant_types,
            &input.redirect_uris,
            &input.post_logout_redirect_uris,
            input.backchannel_logout_uri.as_deref(),
            input.logo_uri.as_deref(),
            input.client_uri.as_deref(),
            input.policy_uri.as_deref(),
            &input.allowed_scopes,
            &self.config.scopes_supported,
            self.config.allow_insecure_http,
        )?;
        let is_confidential = input.client_type == OAuthClientType::Confidential;
        let (client_secret, secret_id, secrets, client_secret_hash) = if is_confidential {
            let raw_secret = match input
                .initial_secret_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(existing) => existing.to_owned(),
                None => generate_token("kxcs_")?,
            };
            let sec_id = generate_token("sec_")?;
            let hash = hash_secret(&raw_secret);
            let secret_rec = StoredClientSecret {
                id: sec_id.clone(),
                secret_hash: hash.clone(),
                prefix: secret_prefix(&raw_secret),
                created_at: now,
                expires_at: None,
                revoked_at: None,
                last_used_at: None,
            };
            (Some(raw_secret), Some(sec_id), vec![secret_rec], Some(hash))
        } else {
            (None, None, Vec::new(), None)
        };
        let client = StoredClient {
            client_id: client_id.clone(),
            client_name: validated.client_name,
            client_secret_hash,
            is_confidential,
            is_active: true,
            skip_consent: input.skip_consent,
            access_token_format: input.access_token_format,
            redirect_uris: validated.redirect_uris,
            post_logout_redirect_uris: validated.post_logout_redirect_uris,
            grant_types: validated.grant_types,
            response_types: validated.response_types,
            allowed_scopes: validated.allowed_scopes,
            audiences: clean_list(&input.audiences),
            backchannel_logout_uri: validated.backchannel_logout_uri,
            is_dynamic: true,
            created_at: now,
            client_type: input.client_type,
            description: opt_trimmed(input.description.as_deref()),
            logo_uri: validated.logo_uri,
            client_uri: validated.client_uri,
            policy_uri: validated.policy_uri,
            allowed_claims: clean_list(&input.allowed_claims),
            allowed_app_roles: clean_list(&input.allowed_app_roles),
            secrets,
            last_used_at: None,
        };
        self.store.upsert_client(client.clone()).await?;
        self.client_cache.put(&client_id, Some(client.clone()));
        self.emit_audit(
            self.audit_event(OAuthAuditKind::ClientCreated, now)
                .with_client_id(client_id),
        );
        Ok(CreatedClientResult {
            client,
            client_secret,
            secret_id,
        })
    }

    /// 更新已有客户端元数据、授权模式、回调 URI、声明与角色配置，并立即按 `client_id` 热刷新。
    pub async fn update_client(
        &self,
        client_id: &str,
        input: UpdateClientInput,
    ) -> Result<StoredClient, OAuthProviderError> {
        let now = now_unix_secs()?;
        let mut client = self.store.find_client(client_id).await?.ok_or_else(|| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "unknown client_id")
        })?;
        let validated = validate_client_fields(
            &input.client_name,
            input.client_type,
            &input.grant_types,
            &input.redirect_uris,
            &input.post_logout_redirect_uris,
            input.backchannel_logout_uri.as_deref(),
            input.logo_uri.as_deref(),
            input.client_uri.as_deref(),
            input.policy_uri.as_deref(),
            &input.allowed_scopes,
            &self.config.scopes_supported,
            self.config.allow_insecure_http,
        )?;
        let next_confidential = input.client_type == OAuthClientType::Confidential;
        if next_confidential && client.active_secret_count(now) == 0 {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClientMetadata,
                "confidential client requires at least one active secret; rotate secret first",
            ));
        }
        client.client_name = validated.client_name;
        client.description = opt_trimmed(input.description.as_deref());
        client.logo_uri = validated.logo_uri;
        client.client_uri = validated.client_uri;
        client.policy_uri = validated.policy_uri;
        client.client_type = input.client_type;
        client.is_confidential = next_confidential;
        if !next_confidential {
            client.secrets.clear();
            client.client_secret_hash = None;
        }
        client.grant_types = validated.grant_types;
        client.response_types = validated.response_types;
        client.redirect_uris = validated.redirect_uris;
        client.post_logout_redirect_uris = validated.post_logout_redirect_uris;
        client.backchannel_logout_uri = validated.backchannel_logout_uri;
        client.allowed_scopes = validated.allowed_scopes;
        client.allowed_claims = clean_list(&input.allowed_claims);
        client.allowed_app_roles = clean_list(&input.allowed_app_roles);
        client.audiences = clean_list(&input.audiences);
        client.skip_consent = input.skip_consent;
        client.access_token_format = input.access_token_format;
        self.store.upsert_client(client.clone()).await?;
        self.client_cache.put(client_id, Some(client.clone()));
        self.emit_audit(
            self.audit_event(OAuthAuditKind::ClientUpdated, now)
                .with_client_id(client_id.to_owned()),
        );
        Ok(client)
    }

    /// 启用或停用客户端；停用时立即吊销该客户端全部活跃令牌并按需通知下游 Back-Channel Logout。
    pub async fn set_client_active(
        &self,
        client_id: &str,
        active: bool,
        extra_logout_claims: Map<String, Value>,
    ) -> Result<(StoredClient, u64, usize), OAuthProviderError> {
        let now = now_unix_secs()?;
        let mut client = self.store.find_client(client_id).await?.ok_or_else(|| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "unknown client_id")
        })?;
        client.is_active = active;
        self.store.upsert_client(client.clone()).await?;
        self.client_cache.put(client_id, Some(client.clone()));
        let mut revoked_tokens = 0_u64;
        let mut logout_enqueued = 0_usize;
        if !active {
            let subjects = self
                .store
                .list_client_active_subjects(client_id, now)
                .await?;
            revoked_tokens = self.store.revoke_client_tokens(client_id, now).await?;
            logout_enqueued = self
                .enqueue_client_backchannel_logouts(&client, &subjects, extra_logout_claims, now)
                .await?;
            self.emit_audit(
                self.audit_event(OAuthAuditKind::ClientDisabled, now)
                    .with_client_id(client_id.to_owned())
                    .with_metadata("revoked_tokens", Value::from(revoked_tokens)),
            );
        } else {
            self.emit_audit(
                self.audit_event(OAuthAuditKind::ClientEnabled, now)
                    .with_client_id(client_id.to_owned()),
            );
        }
        Ok((client, revoked_tokens, logout_enqueued))
    }

    /// 删除客户端并清理其令牌与同意记录；同时立即从热缓存驱逐。
    pub async fn delete_client(&self, client_id: &str) -> Result<bool, OAuthProviderError> {
        let now = now_unix_secs()?;
        let _ = self.store.revoke_client_tokens(client_id, now).await?;
        let deleted = self.store.delete_client(client_id).await?;
        self.client_cache.invalidate(client_id);
        if deleted {
            self.emit_audit(
                self.audit_event(OAuthAuditKind::ClientDeleted, now)
                    .with_client_id(client_id.to_owned()),
            );
        }
        Ok(deleted)
    }
}
