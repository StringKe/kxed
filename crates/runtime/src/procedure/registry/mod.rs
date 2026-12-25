mod routes;
mod visibility;

pub use routes::{check_app_route_conflicts, rest_route_infos};
use routes::{check_http_input_alignment, check_http_routes};
pub(crate) use visibility::{
    PluginBuiltinsGuard, is_hidden_plugin_builtin, is_plugin_builtin, is_visible,
    plugin_builtins_active,
};

use super::{Caller, HttpMethod, ProcedureDescriptor, WireOutput};
use futures_util::future::BoxFuture;
use kxed_core::http::Method;
use kxed_core::{AppCtx, AppErr};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

/// 对外入口的调用形态：JSON 进，结果或元素流出；由宏按具体类型生成。
pub type JsonCall = fn(AppCtx, Caller, Value) -> BoxFuture<'static, Result<WireOutput, AppErr>>;

/// 框架与官方插件自身登记的内置 procedure 前缀。
pub const BUILTIN_PREFIXES: [&str; 5] = ["task.", "session.", "upload.", "auth.", "ops."];

/// 协议适配插件（如 `McpPlugin`、`GrpcProceduresPlugin`）经 `PluginDeclaration::publish` 发布的传输入口：外层路径门禁放行握手与路由，具体 procedure 是否公开或要求身份由内部 `Session` 裁决。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcedureTransportEndpoint {
    /// 单一 `POST` 端点（例如 `POST /mcp`）。
    ExactPost(String),
    /// 单层方法后缀 `POST <prefix>/{method}`（例如 `POST /kxed.rpc.Kxed/{method}`）。
    PrefixPost(String),
}

impl ProcedureTransportEndpoint {
    pub fn exact_post(path: impl Into<String>) -> Self {
        Self::ExactPost(path.into())
    }

    pub fn prefix_post(prefix: impl Into<String>) -> Self {
        Self::PrefixPost(prefix.into())
    }

    pub fn matches(&self, method: &Method, canonical_path: &str) -> bool {
        if *method != Method::POST {
            return false;
        }
        match self {
            Self::ExactPost(target) => canonical_path == target,
            Self::PrefixPost(prefix) => canonical_path
                .strip_prefix(prefix.as_str())
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|segment| !segment.is_empty() && !segment.contains('/')),
        }
    }

    /// 放行侧同时核对原始未解码路径，防止百分号编码的传输前缀绕过门禁落入下游受保护的动态路由或 fallback。
    pub fn matches_request(&self, method: &Method, raw_path: &str, canonical_path: &str) -> bool {
        self.matches(method, canonical_path) && self.matches(method, raw_path)
    }
}

/// 宏为每个 procedure 提交一条；名字重复在启动时失败。
pub struct ProcedureRegistration {
    pub descriptor: &'static ProcedureDescriptor,
    pub call: JsonCall,
    pub admit: super::JsonAdmit,
    pub validate: super::JsonValidate,
}

inventory::collect!(ProcedureRegistration);

static BY_NAME: LazyLock<HashMap<&'static str, &'static ProcedureRegistration>> =
    LazyLock::new(|| {
        procedures()
            .map(|registration| (registration.descriptor.name, registration))
            .collect()
    });

struct PublicHttpMatchers {
    by_method: BTreeMap<HttpMethod, matchit::Router<(&'static str, &'static str)>>,
    rpc_names: BTreeSet<&'static str>,
}

static PUBLIC_HTTP: LazyLock<PublicHttpMatchers> = LazyLock::new(|| {
    let mut by_method: BTreeMap<HttpMethod, matchit::Router<(&'static str, &'static str)>> =
        BTreeMap::new();
    let mut rpc_names: BTreeSet<&'static str> = BTreeSet::new();
    for registration in procedures() {
        let descriptor = registration.descriptor;
        if !descriptor.public || descriptor.internal {
            continue;
        }
        rpc_names.insert(descriptor.name);
        let Some(route) = descriptor.http else {
            continue;
        };
        let _ = by_method
            .entry(route.method)
            .or_default()
            .insert(route.path, (route.path, descriptor.name));
    }
    PublicHttpMatchers {
        by_method,
        rpc_names,
    }
});

pub fn procedures() -> impl Iterator<Item = &'static ProcedureRegistration> {
    inventory::iter::<ProcedureRegistration>.into_iter()
}

pub(crate) fn find_raw(name: &str) -> Option<&'static ProcedureRegistration> {
    BY_NAME.get(name).copied()
}

pub(crate) fn find_visible(
    name: &str,
    plugin_builtins: bool,
) -> Option<&'static ProcedureRegistration> {
    find_raw(name).filter(|registration| is_visible(registration.descriptor, plugin_builtins))
}

pub fn find(name: &str) -> Option<&'static ProcedureRegistration> {
    find_raw(name).filter(|registration| !is_hidden_plugin_builtin(registration.descriptor.name))
}

/// 当前二进制是否声明了应用自己的对外 procedure（不含框架内置的 `session.*`、`upload.*`、`task.*`、`auth.*`、`ops.*`）。
pub fn has_user_external_procedures() -> bool {
    procedures().any(|registration| {
        let descriptor = registration.descriptor;
        !descriptor.internal
            && !BUILTIN_PREFIXES
                .iter()
                .any(|prefix| descriptor.name.starts_with(prefix))
    })
}

/// 对外 procedure（不含 `internal` 与未启用的官方插件内置 procedure），按名字排序；`_describe`、OpenAPI、命令与各适配器的列表都取这一份。
pub fn public_list() -> Vec<&'static ProcedureDescriptor> {
    public_list_with(plugin_builtins_active())
}

pub(crate) fn public_list_with(plugin_builtins: bool) -> Vec<&'static ProcedureDescriptor> {
    let mut listed: Vec<&'static ProcedureDescriptor> = procedures()
        .map(|registration| registration.descriptor)
        .filter(|descriptor| is_visible(descriptor, plugin_builtins))
        .collect();
    listed.sort_by_key(|descriptor| descriptor.name);
    listed
}

/// 对外 procedure 的 HTTP 路径前缀，挂载路由与认证匿名路径都用它。
pub const RPC_PREFIX: &str = "/_rpc";

/// 页面里 `$kxed.rpc` 用的脚本，属于保留路径，任何登录策略下均可匿名取到；同为保留路径的 `/_rpc/_describe` 要求身份（见 `transport::http`）。
pub const RPC_CLIENT_PATH: &str = "/_rpc/_client.js";

/// procedure 的 WebSocket 入口。连接握手时没有 Cookie 身份，Bearer 由适配器在子协议或首帧读取，认证层必须放行升级。
pub const RPC_WS_PATH: &str = "/_rpc/ws";

/// `ProcedurePlugin` 在 build 阶段放进 AppState，表示 `/_rpc` 会挂载；OpenAPI 投影据此判断文档里的端点是否真实存在。
#[derive(Clone, Copy, Debug)]
pub struct RpcEndpoint {
    pub api_version: u32,
}

/// `public` procedure 在 `/_rpc/{name}` 上的精确路径列表（不含 REST 路径，避免被前缀表当作子树放行）。
pub fn public_rpc_paths() -> impl Iterator<Item = String> {
    let builtins = plugin_builtins_active();
    procedures()
        .filter(move |registration| {
            registration.descriptor.public && is_visible(registration.descriptor, builtins)
        })
        .map(|registration| format!("{RPC_PREFIX}/{}", registration.descriptor.name))
}

/// 判断解码后的路径是否精确命中 `/_rpc/{public_name}`、`/_rpc/_client.js` 或 `/_rpc/ws`。
pub fn matches_public_rpc_or_asset(canonical_path: &str) -> bool {
    if canonical_path == RPC_CLIENT_PATH || canonical_path == RPC_WS_PATH {
        return true;
    }
    canonical_path
        .strip_prefix("/_rpc/")
        .is_some_and(|name| !is_hidden_plugin_builtin(name) && PUBLIC_HTTP.rpc_names.contains(name))
}

/// 按 HTTP 方法与解码后的路径判断是否命中匿名可达的 procedure 入口（含 `/_rpc/_client.js`、`/_rpc/ws`、`POST /_rpc/{public_name}` 以及 `public` procedure 对应 HTTP 方法的 REST 路由）。
pub fn matches_public_http(method: &Method, canonical_path: &str) -> bool {
    matches_public_http_request(method, canonical_path, canonical_path)
}

/// 真实 HTTP 请求的公开入口判定：要求原始未解码路径与解码路径命中同一条公开路由，防止 `/orders/%70ublic` 解码后借 `/orders/public` 豁免门禁，随后在路由器中落入受保护的 `/orders/{id}`。
pub fn matches_public_http_request(method: &Method, raw_path: &str, canonical_path: &str) -> bool {
    if (*method == Method::GET || *method == Method::HEAD)
        && canonical_path == RPC_CLIENT_PATH
        && raw_path == RPC_CLIENT_PATH
    {
        return true;
    }
    if *method == Method::GET && canonical_path == RPC_WS_PATH && raw_path == RPC_WS_PATH {
        return true;
    }
    if *method == Method::POST
        && raw_path.starts_with("/_rpc/")
        && canonical_path.strip_prefix("/_rpc/").is_some_and(|name| {
            !is_hidden_plugin_builtin(name) && PUBLIC_HTTP.rpc_names.contains(name)
        })
    {
        return true;
    }
    let Some(http_method) = HttpMethod::from_http(method) else {
        return false;
    };
    PUBLIC_HTTP
        .by_method
        .get(&http_method)
        .is_some_and(
            |router| match (router.at(canonical_path), router.at(raw_path)) {
                (Ok(canonical), Ok(raw)) => {
                    *canonical.value == *raw.value && !is_hidden_plugin_builtin(canonical.value.1)
                }
                _ => false,
            },
        )
}

/// 启动期核对：名字唯一，带 `Found` 的 input 禁止重复声明 `id` 字段，HTTP REST 路由不冲突且占位符与 input 字段对齐。
pub fn validate_registry() -> Result<(), String> {
    check_names(procedures().map(|registration| registration.descriptor))?;
    for registration in procedures() {
        check_bound_fields(registration.descriptor)?;
        check_http_input_alignment(registration.descriptor)?;
    }
    check_http_routes(procedures().map(|registration| registration.descriptor))?;
    check_events(procedures().map(|registration| registration.descriptor))?;
    Ok(())
}

/// 事件名唯一，topic 模板恰一个占位；`ctx.publish::<E>` 按事件名反查，两个订阅者声明同一事件就无处投递。
fn check_events<'a>(
    descriptors: impl Iterator<Item = &'a ProcedureDescriptor>,
) -> Result<(), String> {
    let mut seen: HashMap<String, &str> = HashMap::new();
    for descriptor in descriptors {
        let Some(event) = &descriptor.event else {
            continue;
        };
        if super::topic::split(event.topic).is_none() {
            return Err(format!(
                "procedure `{}` ({}) declares topic `{}` without exactly one {{field}} placeholder",
                descriptor.name, descriptor.source, event.topic
            ));
        }
        let name = (event.name)().into_owned();
        if let Some(previous) = seen.insert(name.clone(), descriptor.source) {
            return Err(format!(
                "event `{name}` is declared by {previous} and {}; one subscription owns an event",
                descriptor.source
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_names<'a>(
    descriptors: impl Iterator<Item = &'a ProcedureDescriptor>,
) -> Result<(), String> {
    let mut seen: HashMap<&str, &str> = HashMap::new();
    for descriptor in descriptors {
        if let Some(previous) = seen.insert(descriptor.name, descriptor.source) {
            return Err(format!(
                "procedure name `{}` is declared twice: {previous} and {}; give one of them name = \"..\"",
                descriptor.name, descriptor.source
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_bound_fields(descriptor: &ProcedureDescriptor) -> Result<(), String> {
    let Some(fields) = descriptor.fields else {
        return Ok(());
    };
    if declares_id(&fields()) {
        return Err(format!(
            "procedure `{}` ({}) binds a record by `id`, so its input must not declare an `id` field; rename the field",
            descriptor.name, descriptor.source
        ));
    }
    Ok(())
}

fn declares_id(document: &Value) -> bool {
    let schema = &document["schema"];
    let resolved = schema["$ref"]
        .as_str()
        .and_then(|reference| reference.rsplit('/').next())
        .map(|name| &document["components"][name])
        .unwrap_or(schema);
    resolved["properties"].get("id").is_some()
}
