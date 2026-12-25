use super::OAuthProviderService;
use crate::auth::provider::config::validate_endpoint_uri;
use crate::auth::provider::crypto::{
    generate_token, hash_secret, is_constant_time_eq, now_unix_secs, parse_scopes,
};
use crate::auth::provider::{
    DynamicClientRegistrationRequest, DynamicClientRegistrationResponse, GRANT_AUTHORIZATION_CODE,
    GRANT_CLIENT_CREDENTIALS, GRANT_DEVICE_CODE, GRANT_REFRESH_TOKEN, OAuthAuditKind,
    OAuthClientType, OAuthErrorCode, OAuthProviderError, StoredClient, StoredClientSecret,
};
use kxed_core::ExposeSecret;

impl OAuthProviderService {
    /// RFC 7591：动态客户端注册（默认关闭，支持初始访问令牌鉴权）。
    pub async fn handle_register(
        &self,
        bearer_token: Option<&str>,
        req: DynamicClientRegistrationRequest,
    ) -> Result<DynamicClientRegistrationResponse, OAuthProviderError> {
        let now = now_unix_secs()?;
        let dcr = &self.config.dynamic_registration;
        if !dcr.enabled {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::AccessDenied,
                "dynamic client registration is disabled",
            ));
        }
        if let Some(expected) = &dcr.initial_access_token {
            let provided = bearer_token.ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "initial access token required for client registration",
                )
            })?;
            if !is_constant_time_eq(provided, expected.expose_secret()) {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "invalid initial access token",
                ));
            }
        }
        if req.redirect_uris.is_empty() {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRedirectUri,
                "redirect_uris must contain at least one URI",
            ));
        }
        for uri in &req.redirect_uris {
            validate_endpoint_uri("redirect_uri", uri, self.config.allow_insecure_http)?;
        }
        for uri in &req.post_logout_redirect_uris {
            validate_endpoint_uri(
                "post_logout_redirect_uri",
                uri,
                self.config.allow_insecure_http,
            )?;
        }
        if let Some(uri) = &req.backchannel_logout_uri {
            validate_endpoint_uri(
                "backchannel_logout_uri",
                uri,
                self.config.allow_insecure_http,
            )?;
        }
        let grant_types = if req.grant_types.is_empty() {
            vec![GRANT_AUTHORIZATION_CODE.to_owned()]
        } else {
            req.grant_types
        };
        for grant in &grant_types {
            let permitted = matches!(
                grant.as_str(),
                GRANT_AUTHORIZATION_CODE
                    | GRANT_REFRESH_TOKEN
                    | GRANT_CLIENT_CREDENTIALS
                    | GRANT_DEVICE_CODE
            ) && dcr
                .allowed_grant_types
                .iter()
                .any(|allowed| allowed == grant);
            if !permitted {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidClientMetadata,
                    format!("grant_type `{grant}` is not permitted for dynamic registration"),
                ));
            }
        }
        let response_types = if req.response_types.is_empty() {
            vec!["code".to_owned()]
        } else {
            req.response_types
        };
        if response_types.iter().any(|rt| rt != "code") {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClientMetadata,
                "only response_type=code is supported",
            ));
        }
        let scopes = match req.scope.as_deref() {
            Some(raw) if !raw.trim().is_empty() => {
                let parsed = parse_scopes(raw);
                for scope in &parsed {
                    if !dcr.allowed_scopes.iter().any(|allowed| allowed == scope) {
                        return Err(OAuthProviderError::protocol(
                            OAuthErrorCode::InvalidClientMetadata,
                            format!("scope `{scope}` is not permitted for dynamic registration"),
                        ));
                    }
                }
                parsed
            }
            _ => dcr.allowed_scopes.clone(),
        };
        let auth_method = req
            .token_endpoint_auth_method
            .unwrap_or_else(|| "client_secret_basic".to_owned());
        let is_confidential = match auth_method.as_str() {
            "client_secret_basic" | "client_secret_post" => true,
            "none" => false,
            _ => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidClientMetadata,
                    "unsupported token_endpoint_auth_method",
                ));
            }
        };
        let client_id = generate_token("kxc_")?;
        let client_secret = if is_confidential {
            Some(generate_token("kxcs_")?)
        } else {
            None
        };
        let client_name = req
            .client_name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| client_id.clone());
        let secret_hash = client_secret.as_deref().map(hash_secret);
        let secrets = match (&client_secret, &secret_hash) {
            (Some(raw), Some(hash)) => vec![StoredClientSecret {
                id: generate_token("sec_")?,
                secret_hash: hash.clone(),
                prefix: raw.chars().take(12).collect(),
                created_at: now,
                expires_at: None,
                revoked_at: None,
                last_used_at: None,
            }],
            _ => Vec::new(),
        };
        let stored = StoredClient {
            client_id: client_id.clone(),
            client_name: client_name.clone(),
            client_secret_hash: secret_hash,
            is_confidential,
            is_active: true,
            skip_consent: false,
            access_token_format: None,
            redirect_uris: req.redirect_uris.clone(),
            post_logout_redirect_uris: req.post_logout_redirect_uris,
            grant_types: grant_types.clone(),
            response_types: response_types.clone(),
            allowed_scopes: scopes.clone(),
            audiences: Vec::new(),
            backchannel_logout_uri: req.backchannel_logout_uri,
            is_dynamic: true,
            created_at: now,
            client_type: if is_confidential {
                OAuthClientType::Confidential
            } else {
                OAuthClientType::Public
            },
            description: None,
            logo_uri: None,
            client_uri: None,
            policy_uri: None,
            allowed_claims: Vec::new(),
            allowed_app_roles: Vec::new(),
            secrets,
            last_used_at: None,
        };
        self.store.upsert_client(stored.clone()).await?;
        self.client_cache.put(&client_id, Some(stored));
        self.emit_audit(
            self.audit_event(OAuthAuditKind::ClientRegistered, now)
                .with_client_id(client_id.clone()),
        );
        Ok(DynamicClientRegistrationResponse {
            client_id,
            client_secret_expires_at: client_secret.as_ref().map(|_| 0),
            client_secret,
            client_id_issued_at: now,
            client_name,
            redirect_uris: req.redirect_uris,
            grant_types,
            response_types,
            token_endpoint_auth_method: auth_method,
            scope: scopes.join(" "),
        })
    }
}
