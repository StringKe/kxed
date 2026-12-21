//! JSON-RPC 2.0 挂入 Axum Router 的只读运行时状态与方法名解析。

use super::events::SharedJsonRpcEventHook;
use super::flexible::{JsonRpcAuthenticator, JsonRpcDispatcher, SharedMethodHandler};
use super::strict::{JsonRpcProtocolErrorFormatter, JsonRpcStrictSingleOptions};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 挂入 Axum Router 的只读运行时状态。
pub(crate) struct JsonRpcState {
    pub(crate) max_batch_size: usize,
    pub(crate) max_body_bytes: usize,
    pub(crate) batch_enabled: bool,
    pub(crate) notifications_enabled: bool,
    pub(crate) require_params_field: bool,
    pub(crate) require_object_params: bool,
    pub(crate) auth_before_parse: bool,
    pub(crate) strict_single: Option<JsonRpcStrictSingleOptions>,
    pub(crate) protocol_error_formatter: Option<Arc<dyn JsonRpcProtocolErrorFormatter>>,
    pub(crate) procedure_fallback: bool,
    pub(crate) error_formatter: Option<kxed_core::SharedErrorFormatter>,
    pub(crate) aliases: BTreeMap<String, String>,
    pub(crate) prefix_mappings: Vec<(String, String)>,
    pub(crate) authenticator: Option<Arc<dyn JsonRpcAuthenticator>>,
    pub(crate) dispatcher: Option<Arc<dyn JsonRpcDispatcher>>,
    pub(crate) method_handlers: BTreeMap<String, SharedMethodHandler>,
    pub(crate) resource_metadata_url: Option<String>,
    pub(crate) event_hook: Option<SharedJsonRpcEventHook>,
}

impl JsonRpcState {
    /// 依次按精确别名、最长前缀映射解析目标 procedure 名，未命中则保持原名。
    pub(crate) fn resolve_method<'a>(&'a self, method: &'a str) -> Cow<'a, str> {
        if let Some(target) = self.aliases.get(method) {
            return Cow::Borrowed(target.as_str());
        }
        for (external, target) in &self.prefix_mappings {
            if let Some(rest) = method.strip_prefix(external.as_str()) {
                return Cow::Owned(format!("{target}{rest}"));
            }
        }
        Cow::Borrowed(method)
    }
}
