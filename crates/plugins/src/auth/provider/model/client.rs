use crate::auth::provider::crypto::is_constant_time_eq;
use crate::auth::provider::AccessTokenFormat;
use serde::{Deserialize, Serialize};

/// OAuth 2.1 客户端类型分类。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthClientType {
    #[default]
    Confidential,
    Public,
    Device,
}

impl OAuthClientType {
    /// 返回持久化和展示用的稳定小写标识。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confidential => "confidential",
            Self::Public => "public",
            Self::Device => "device",
        }
    }

    /// 从持久化字符串解析客户端类型。
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "confidential" => Some(Self::Confidential),
            "public" => Some(Self::Public),
            "device" => Some(Self::Device),
            _ => None,
        }
    }
}

/// 单个客户端密钥元数据（仅存 SHA-256 哈希与脱敏前缀，严禁存明文）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredClientSecret {
    pub id: String,
    pub secret_hash: String,
    pub prefix: String,
    pub created_at: i64,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub revoked_at: Option<i64>,
    #[serde(default)]
    pub last_used_at: Option<i64>,
}

impl StoredClientSecret {
    /// 判断该密钥在 `now` 时刻是否仍处于可用状态（未吊销且未过期）。
    pub fn is_valid_at(&self, now: i64) -> bool {
        self.revoked_at.is_none() && self.expires_at.is_none_or(|exp| exp > now)
    }

    /// 判断该密钥是否为无过期时间的当前主密钥。
    pub fn is_primary(&self, now: i64) -> bool {
        self.is_valid_at(now) && self.expires_at.is_none()
    }

    /// 判断该密钥是否处于轮换宽限期内。
    pub fn is_in_grace(&self, now: i64) -> bool {
        self.revoked_at.is_none() && self.expires_at.is_some_and(|exp| exp > now)
    }
}

/// 持久化的 OAuth 客户端模型（静态、动态与控制台创建统一数据结构）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredClient {
    pub client_id: String,
    pub client_name: String,
    pub client_secret_hash: Option<String>,
    pub is_confidential: bool,
    pub is_active: bool,
    pub skip_consent: bool,
    pub access_token_format: Option<AccessTokenFormat>,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub grant_types: Vec<String>,
    pub response_types: Vec<String>,
    pub allowed_scopes: Vec<String>,
    pub audiences: Vec<String>,
    pub backchannel_logout_uri: Option<String>,
    pub is_dynamic: bool,
    pub created_at: i64,
    #[serde(default)]
    pub client_type: OAuthClientType,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub logo_uri: Option<String>,
    #[serde(default)]
    pub client_uri: Option<String>,
    #[serde(default)]
    pub policy_uri: Option<String>,
    #[serde(default)]
    pub allowed_claims: Vec<String>,
    #[serde(default)]
    pub allowed_app_roles: Vec<String>,
    #[serde(default)]
    pub secrets: Vec<StoredClientSecret>,
    #[serde(default)]
    pub last_used_at: Option<i64>,
}

impl StoredClient {
    /// 精确匹配回调 `redirect_uri`（逐字节相等，严禁通配）。
    pub fn allows_redirect_uri(&self, uri: &str) -> bool {
        self.redirect_uris.iter().any(|allowed| allowed == uri)
    }

    /// 精确匹配登出回跳 `post_logout_redirect_uri`。
    pub fn allows_post_logout_redirect_uri(&self, uri: &str) -> bool {
        self.post_logout_redirect_uris
            .iter()
            .any(|allowed| allowed == uri)
    }

    /// 检查是否允许指定 `grant_type`。
    pub fn allows_grant_type(&self, grant: &str) -> bool {
        self.grant_types.iter().any(|allowed| allowed == grant)
    }

    /// 检查是否允许指定 `response_type`。
    pub fn allows_response_type(&self, response_type: &str) -> bool {
        self.response_types
            .iter()
            .any(|allowed| allowed == response_type)
    }

    /// 返回当前生效的密钥列表；若历史记录仅有 `client_secret_hash`，自动映射为兼容主密钥。
    pub fn effective_secrets(&self) -> Vec<StoredClientSecret> {
        if !self.secrets.is_empty() {
            return self.secrets.clone();
        }
        if let Some(hash) = self
            .client_secret_hash
            .as_deref()
            .filter(|h| !h.trim().is_empty())
        {
            return vec![StoredClientSecret {
                id: "legacy".to_owned(),
                secret_hash: hash.to_owned(),
                prefix: "legacy".to_owned(),
                created_at: self.created_at,
                expires_at: None,
                revoked_at: None,
                last_used_at: self.last_used_at,
            }];
        }
        Vec::new()
    }

    /// 常时比对候选密钥哈希，命中任一有效密钥返回其 `secret_id`。
    pub fn match_secret(&self, candidate_hash: &str, now: i64) -> Option<String> {
        let mut matched = None;
        for secret in self.effective_secrets() {
            if secret.is_valid_at(now) && is_constant_time_eq(candidate_hash, &secret.secret_hash) {
                matched = Some(secret.id);
            }
        }
        matched
    }

    /// 统计当前未吊销且未过期的有效密钥数量。
    pub fn active_secret_count(&self, now: i64) -> usize {
        self.effective_secrets()
            .into_iter()
            .filter(|s| s.is_valid_at(now))
            .count()
    }

    /// 将当前有效主密钥哈希同步回写 `client_secret_hash` 兼容列。
    pub fn sync_primary_secret_hash(&mut self, now: i64) {
        let primary = self
            .secrets
            .iter()
            .find(|s| s.is_primary(now))
            .or_else(|| self.secrets.iter().find(|s| s.is_valid_at(now)))
            .map(|s| s.secret_hash.clone());
        if primary.is_some() || !self.secrets.is_empty() {
            self.client_secret_hash = primary;
        }
    }
}
