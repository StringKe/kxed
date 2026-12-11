use super::{AttrValue, PrincipalUid};
use crate::Identity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

/// 二级重认证（RecentAuth）解析结果，随 [`AuthContext`] 进入 Cedar 策略求值。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentAuth {
    pub verified: bool,
    pub age_secs: u64,
    pub factor: String,
}

impl RecentAuth {
    pub fn verified(age_secs: u64, factor: impl Into<String>) -> Self {
        Self {
            verified: true,
            age_secs,
            factor: factor.into(),
        }
    }

    pub fn unverified() -> Self {
        Self {
            verified: false,
            age_secs: u64::MAX,
            factor: String::new(),
        }
    }
}

/// 统一的认证与请求安全上下文，由 `plugins::auth::authn` 注入并透传至 Cedar 引擎与审计。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthContext {
    pub tenant: Option<String>,
    pub is_restricted_token: bool,
    pub token_abilities: BTreeSet<String>,
    pub recent_auth: Option<RecentAuth>,
    pub impersonator: Option<PrincipalUid>,
    pub on_behalf_of: Option<PrincipalUid>,
    pub auth_scheme: Option<String>,
    pub is_cookie_session: bool,
    pub client_ip: Option<IpAddr>,
    pub credential_id: Option<String>,
    pub request_id: Option<String>,
    /// 系统任务逃生口原因（由 `SystemCall` 强类型注入顶层上下文）。
    pub system_call_reason: Option<String>,
    /// 扩展杂项元数据：统一收口到独立 `metadata` 字段，不扁平化铺入 Cedar Context 顶层。
    #[serde(default)]
    pub metadata: BTreeMap<String, AttrValue>,
}

impl AuthContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// 从现有 [`Identity`] 派生基础 [`AuthContext`]，保留租户、受限 Token abilities、模拟者、凭据形态与凭据 ID。
    pub fn from_identity(identity: &Identity) -> Self {
        let (is_restricted_token, token_abilities) = match identity.abilities() {
            Some(abilities) => (
                true,
                abilities.iter().map(|item| item.to_string()).collect(),
            ),
            None => (false, BTreeSet::new()),
        };
        let impersonator = identity
            .impersonator()
            .and_then(|imp| PrincipalUid::new(imp.guard().as_str(), imp.subject()).ok());
        Self {
            tenant: identity.tenant().map(str::to_owned),
            is_restricted_token,
            token_abilities,
            recent_auth: None,
            impersonator,
            on_behalf_of: None,
            auth_scheme: Some(identity.scheme().to_owned()),
            is_cookie_session: identity.is_cookie_session(),
            client_ip: None,
            credential_id: identity.credential_id().map(str::to_owned),
            request_id: None,
            system_call_reason: None,
            metadata: BTreeMap::new(),
        }
    }

    /// 以 `fallback` 补齐当前上下文中尚未设置的字段（已有显式值优先，全字段显式解构防漏）。
    pub fn fill_missing_from(&mut self, fallback: Self) {
        let Self {
            tenant,
            is_restricted_token,
            token_abilities,
            recent_auth,
            impersonator,
            on_behalf_of,
            auth_scheme,
            is_cookie_session,
            client_ip,
            credential_id,
            request_id,
            system_call_reason,
            metadata,
        } = fallback;
        if self.tenant.is_none() {
            self.tenant = tenant;
        }
        if !self.is_restricted_token && is_restricted_token {
            self.is_restricted_token = true;
            self.token_abilities = token_abilities;
        }
        if self.recent_auth.is_none() {
            self.recent_auth = recent_auth;
        }
        if self.impersonator.is_none() {
            self.impersonator = impersonator;
        }
        if self.on_behalf_of.is_none() {
            self.on_behalf_of = on_behalf_of;
        }
        if self.auth_scheme.is_none() {
            self.auth_scheme = auth_scheme;
        }
        if !self.is_cookie_session {
            self.is_cookie_session = is_cookie_session;
        }
        if self.client_ip.is_none() {
            self.client_ip = client_ip;
        }
        if self.credential_id.is_none() {
            self.credential_id = credential_id;
        }
        if self.request_id.is_none() {
            self.request_id = request_id;
        }
        if self.system_call_reason.is_none() {
            self.system_call_reason = system_call_reason;
        }
        for (key, value) in metadata {
            self.metadata.entry(key).or_insert(value);
        }
    }

    #[must_use]
    pub fn with_tenant(mut self, tenant: impl Into<String>) -> Self {
        self.tenant = Some(tenant.into());
        self
    }

    #[must_use]
    pub fn with_restricted_token<I, S>(mut self, abilities: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.is_restricted_token = true;
        self.token_abilities = abilities.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn with_recent_auth(mut self, recent_auth: RecentAuth) -> Self {
        self.recent_auth = Some(recent_auth);
        self
    }

    #[must_use]
    pub fn with_impersonator(mut self, impersonator: PrincipalUid) -> Self {
        self.impersonator = Some(impersonator);
        self
    }

    #[must_use]
    pub fn with_on_behalf_of(mut self, on_behalf_of: PrincipalUid) -> Self {
        self.on_behalf_of = Some(on_behalf_of);
        self
    }

    #[must_use]
    pub fn with_auth_scheme(mut self, scheme: impl Into<String>) -> Self {
        self.auth_scheme = Some(scheme.into());
        self
    }

    #[must_use]
    pub fn with_cookie_session(mut self, is_cookie_session: bool) -> Self {
        self.is_cookie_session = is_cookie_session;
        self
    }

    #[must_use]
    pub fn with_client_ip(mut self, ip: IpAddr) -> Self {
        self.client_ip = Some(ip);
        self
    }

    #[must_use]
    pub fn with_credential_id(mut self, credential_id: impl Into<String>) -> Self {
        self.credential_id = Some(credential_id.into());
        self
    }

    #[must_use]
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    #[must_use]
    pub fn with_system_call_reason(mut self, reason: impl Into<String>) -> Self {
        self.system_call_reason = Some(reason.into());
        self
    }

    /// 写入扩展杂项元数据（存入独立 `context.metadata` 字段，不扁平化进顶层上下文）。
    #[must_use]
    pub fn with_metadata(mut self, key: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }
}
