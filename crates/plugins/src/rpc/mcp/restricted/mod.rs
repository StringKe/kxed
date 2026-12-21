//! 受限 MCP 显式只读查询注册模式：公开类型、预算配置、强类型查询注册表与启动期硬校验。

mod context;
mod protocol;
mod response;
mod timeout;

#[cfg(test)]
mod tests;

pub(crate) use protocol::handle_request;

use crate::rpc::mcp::schema::input_schema;
use kxed_core::auth::{AttrValue, BoxFuture, PrincipalUid};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_runtime::procedure::{
    execute, Caller, Position, Procedure, ProcedureDescriptor, ProcedureKind,
};
use serde::Serialize;
use serde_json::Value;
use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{Display, Formatter};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

/// 受限 MCP 单请求默认超时时间（4 秒）。
pub const DEFAULT_RESTRICTED_TIMEOUT: Duration = Duration::from_secs(4);
/// 受限 MCP 单响应体默认上限（64 KiB）。
pub const DEFAULT_RESTRICTED_MAX_RESPONSE_BYTES: usize = 64 * 1024;

/// 受限 MCP 单请求预算配置（超时与响应体上限）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestrictedMcpConfig {
    timeout: Duration,
    max_response_bytes: usize,
}

impl Default for RestrictedMcpConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl RestrictedMcpConfig {
    /// 创建默认预算配置（单请求 4 秒超时，单响应最大 64 KiB）。
    pub fn new() -> Self {
        Self {
            timeout: DEFAULT_RESTRICTED_TIMEOUT,
            max_response_bytes: DEFAULT_RESTRICTED_MAX_RESPONSE_BYTES,
        }
    }

    /// 设置单请求超时上限（必须大于 0）。
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 设置单响应体最大字节数（必须大于 0）。
    #[must_use]
    pub fn with_max_response_bytes(mut self, max_bytes: usize) -> Self {
        self.max_response_bytes = max_bytes;
        self
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn max_response_bytes(&self) -> usize {
        self.max_response_bytes
    }

    pub(crate) fn validate(&self) -> PluginResult {
        if self.timeout.is_zero() {
            return Err(PluginError::config(
                "restricted mcp timeout must be greater than 0",
            ));
        }
        if self.max_response_bytes == 0 {
            return Err(PluginError::config(
                "restricted mcp max_response_bytes must be greater than 0",
            ));
        }
        Ok(())
    }
}

/// 受限 MCP PAT 认证错误（分别映射 HTTP 401 / 403 / 503）。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RestrictedMcpAuthError {
    /// 缺失、无效、过期或已撤销的 PAT，映射 HTTP 401。
    Unauthenticated,
    /// 令牌有效但无权访问目标端点，映射 HTTP 403。
    Forbidden,
    /// 认证服务或上游暂不可用（fail-closed），映射 HTTP 503。
    Unavailable,
}

impl Display for RestrictedMcpAuthError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthenticated => formatter.write_str("restricted MCP authentication required"),
            Self::Forbidden => formatter.write_str("restricted MCP access forbidden"),
            Self::Unavailable => {
                formatter.write_str("restricted MCP authentication service unavailable")
            }
        }
    }
}

impl std::error::Error for RestrictedMcpAuthError {}

/// 传递给 [`RestrictedMcpAuthenticator`] 的单次请求元数据（不含 Bearer 明文与请求体）。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RestrictedMcpRequest {
    pub method: String,
    pub tool_name: Option<String>,
    pub request_id: String,
    pub client_ip: Option<IpAddr>,
}

/// 通过 PAT 验证后返回的不可变调用方身份快照。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RestrictedMcpIdentity {
    pub principal: PrincipalUid,
    pub tenant: Option<String>,
    pub scopes: BTreeSet<String>,
    pub credential_id: String,
    pub metadata: BTreeMap<String, AttrValue>,
}

impl RestrictedMcpIdentity {
    /// 以已验证主体和凭据 ID 构造身份，默认无租户、空产品能力集合与空元数据。
    pub fn new(principal: PrincipalUid, credential_id: impl Into<String>) -> Self {
        Self {
            principal,
            tenant: None,
            scopes: BTreeSet::new(),
            credential_id: credential_id.into(),
            metadata: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn with_tenant(mut self, tenant: impl Into<String>) -> Self {
        self.tenant = Some(tenant.into());
        self
    }

    #[must_use]
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scopes.insert(scope.into());
        self
    }

    #[must_use]
    pub fn with_scopes<I, S>(mut self, scopes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.scopes.extend(scopes.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn with_metadata(mut self, key: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }
}

/// 受限 MCP 可插拔 PAT 异步认证器：仅接受 Bearer PAT，不得借用 Cookie、Mesh 或系统身份。
pub trait RestrictedMcpAuthenticator: Send + Sync + 'static {
    fn authenticate<'a>(
        &'a self,
        ctx: &'a AppCtx,
        token: &'a str,
        request: &'a RestrictedMcpRequest,
    ) -> BoxFuture<'a, Result<RestrictedMcpIdentity, RestrictedMcpAuthError>>;
}

pub(crate) type RestrictedInvoke =
    Arc<dyn Fn(AppCtx, Value) -> BoxFuture<'static, Result<Value, AppErr>> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct RestrictedQueryEntry {
    pub(crate) descriptor: &'static ProcedureDescriptor,
    pub(crate) product_scope: String,
    pub(crate) cedar_action: String,
    pub(crate) input_schema: Value,
    pub(crate) invoke: RestrictedInvoke,
}

#[derive(Clone)]
pub(crate) struct RestrictedMcpRuntime {
    pub(crate) authenticator: Arc<dyn RestrictedMcpAuthenticator>,
    pub(crate) config: RestrictedMcpConfig,
    pub(crate) entries: Vec<RestrictedQueryEntry>,
    pub(crate) by_name: HashMap<&'static str, usize>,
}

pub(crate) struct RestrictedMcpBuilder {
    authenticator: Arc<dyn RestrictedMcpAuthenticator>,
    config: RestrictedMcpConfig,
    entries: Vec<RestrictedQueryEntry>,
}

impl RestrictedMcpBuilder {
    pub(crate) fn new(
        authenticator: Arc<dyn RestrictedMcpAuthenticator>,
        config: RestrictedMcpConfig,
    ) -> Self {
        Self {
            authenticator,
            config,
            entries: Vec::new(),
        }
    }

    pub(crate) fn set_timeout(&mut self, timeout: Duration) {
        self.config = self.config.clone().with_timeout(timeout);
    }

    pub(crate) fn set_max_response_bytes(&mut self, max_bytes: usize) {
        self.config = self.config.clone().with_max_response_bytes(max_bytes);
    }

    pub(crate) fn push_query<P>(&mut self, product_scope: String, cedar_action: String)
    where
        P: Procedure,
        P::Output: Serialize,
    {
        let descriptor = P::descriptor();
        let schema = input_schema(descriptor.input);
        let invoke: RestrictedInvoke = Arc::new(|ctx: AppCtx, raw_input: Value| {
            Box::pin(async move {
                let input = decode_input::<P::Input>(raw_input)?;
                let output = execute::<P>(&ctx, Caller::in_process(), input).await?;
                serde_json::to_value(output).map_err(|error| {
                    AppErr::internal(format!("failed to serialize MCP tool output: {error}"))
                })
            })
        });
        self.entries.push(RestrictedQueryEntry {
            descriptor,
            product_scope,
            cedar_action,
            input_schema: schema,
            invoke,
        });
    }

    pub(crate) fn validate(&self) -> PluginResult {
        self.config.validate()?;
        let mut seen = BTreeSet::new();
        for entry in &self.entries {
            validate_entry(entry, &mut seen)?;
        }
        Ok(())
    }

    pub(crate) fn build_runtime(&self) -> PluginResult<RestrictedMcpRuntime> {
        self.validate()?;
        let mut by_name = HashMap::with_capacity(self.entries.len());
        for (index, entry) in self.entries.iter().enumerate() {
            by_name.insert(entry.descriptor.name, index);
        }
        Ok(RestrictedMcpRuntime {
            authenticator: Arc::clone(&self.authenticator),
            config: self.config.clone(),
            entries: self.entries.clone(),
            by_name,
        })
    }
}

fn validate_entry(
    entry: &RestrictedQueryEntry,
    seen_names: &mut BTreeSet<&'static str>,
) -> PluginResult {
    let descriptor = entry.descriptor;
    let name = descriptor.name;
    if !seen_names.insert(name) {
        return Err(PluginError::config(format!(
            "restricted mcp duplicate tool name: {name}"
        )));
    }
    if entry.product_scope.trim().is_empty() || entry.product_scope.trim() == "*" {
        return Err(PluginError::config(format!(
            "restricted mcp tool {name} requires a non-empty concrete product_scope"
        )));
    }
    if entry.cedar_action.trim().is_empty() {
        return Err(PluginError::config(format!(
            "restricted mcp tool {name} requires a non-empty cedar_action"
        )));
    }
    if descriptor.kind != ProcedureKind::Query {
        return Err(PluginError::config(format!(
            "restricted mcp tool {name} must be a query procedure, got {}",
            descriptor.kind.as_str()
        )));
    }
    if descriptor.position != Position::Local {
        return Err(PluginError::config(format!(
            "restricted mcp tool {name} must execute locally"
        )));
    }
    if descriptor.stream {
        return Err(PluginError::config(format!(
            "restricted mcp tool {name} must not be a streaming procedure"
        )));
    }
    if descriptor.public {
        return Err(PluginError::config(format!(
            "restricted mcp tool {name} must not be public"
        )));
    }
    if descriptor.http.is_some() {
        return Err(PluginError::config(format!(
            "restricted mcp tool {name} must not declare an HTTP/REST route"
        )));
    }
    Ok(())
}

fn decode_input<T: serde::de::DeserializeOwned + 'static>(input: Value) -> Result<T, AppErr> {
    let is_unit = TypeId::of::<T>() == TypeId::of::<()>();
    let normalized = match input {
        Value::Object(fields) if is_unit && fields.is_empty() => Value::Null,
        other => other,
    };
    serde_json::from_value(normalized).map_err(|error| {
        AppErr::new(StatusCode::BAD_REQUEST, error.to_string()).with_code("invalid_json")
    })
}
