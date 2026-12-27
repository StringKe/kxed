//! 统一 gRPC 接入层：同时覆盖原生 tonic 服务挂载（`GrpcRoutes`、`ctx`、`status`）与 procedure 动态导出
//! （`GrpcProceduresPlugin`），两者共用同一套重试分类与 gRPC 状态码映射底座。

#[cfg(feature = "rpc-grpc")]
mod descriptor;
#[cfg(feature = "rpc-grpc")]
mod events;
#[cfg(feature = "grpc")]
mod routes;
#[cfg(feature = "rpc-grpc")]
mod service;
pub mod status;

#[cfg(feature = "rpc-grpc")]
pub use events::{GrpcEvent, GrpcEventHook, GrpcEventOutcome};
#[cfg(feature = "grpc")]
pub use routes::GrpcRoutes;
pub use status::grpc_code_of;
#[cfg(feature = "grpc")]
pub use status::{ctx, status};

#[cfg(feature = "rpc-grpc")]
use crate::rpc::grpc::descriptor::baseline::FieldNumbersBaseline;
#[cfg(feature = "rpc-grpc")]
use crate::rpc::grpc::descriptor::{Generated, PACKAGE, SERVICE, proto_text};
#[cfg(feature = "rpc-grpc")]
use kxed_core::command::RouteInfo;
#[cfg(feature = "rpc-grpc")]
use kxed_core::http::{Router, post};
#[cfg(feature = "rpc-grpc")]
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
#[cfg(feature = "rpc-grpc")]
use kxed_runtime::procedure::{ProcedureTransportEndpoint, public_list};
#[cfg(feature = "rpc-grpc")]
use prost_reflect::{DescriptorPool, MessageDescriptor};
#[cfg(feature = "rpc-grpc")]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(feature = "rpc-grpc")]
use std::sync::Arc;

/// 一个 method 到 procedure 的映射与两端的消息描述。
#[cfg(feature = "rpc-grpc")]
pub(crate) struct Method {
    pub procedure: &'static str,
    pub input: MessageDescriptor,
    pub output: MessageDescriptor,
    pub wrap_input: bool,
    pub wrap_output: bool,
}

/// 插件挂载后 handler 读的只读状态：method 表、生成的 `.proto` 文本、规范化基线 JSON、可省略 repeated 字段表与事件钩子。
#[cfg(feature = "rpc-grpc")]
pub(crate) struct GrpcState {
    pub methods: BTreeMap<String, Method>,
    pub proto: String,
    pub field_numbers_json: String,
    pub omittable_repeated: BTreeMap<String, BTreeSet<String>>,
    pub event_hook: Option<events::SharedGrpcEventHook>,
}

#[cfg(feature = "rpc-grpc")]
#[derive(Clone, Debug, Default)]
enum FieldNumberPolicy {
    #[default]
    Required,
    Baseline(String),
    Ephemeral,
}

/// `GrpcProceduresPlugin::new()` 注册 `POST /kxed.rpc.Kxed/{method}`。
/// 默认要求经 `with_field_numbers_json` 传入检入仓库的字段编号基线，或经 `with_ephemeral_field_numbers` 显式声明不做跨版本演进。
/// 自有的 `.proto` 使用同一模块下的 [`GrpcRoutes`]，两者走不同路径并共用同一份错误码映射。
#[cfg(feature = "rpc-grpc")]
pub struct GrpcProceduresPlugin {
    state: Option<Arc<GrpcState>>,
    event_hook: Option<events::SharedGrpcEventHook>,
    field_number_policy: FieldNumberPolicy,
}

#[cfg(feature = "rpc-grpc")]
impl Default for GrpcProceduresPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "rpc-grpc")]
impl GrpcProceduresPlugin {
    /// 创建默认 gRPC procedure 服务插件实例。
    pub fn new() -> Self {
        Self {
            state: None,
            event_hook: None,
            field_number_policy: FieldNumberPolicy::Required,
        }
    }

    /// 传入检入应用仓库的字段编号基线 JSON：已有字段沿用旧号，已删字段编号进入 `reserved` 不复用，新字段从 `max + 1` 追加。
    #[must_use]
    pub fn with_field_numbers_json(mut self, baseline_json: impl Into<String>) -> Self {
        self.field_number_policy = FieldNumberPolicy::Baseline(baseline_json.into());
        self
    }

    /// 显式声明本服务不做跨版本字段演进兼容，允许按当前 schema 临时分配字段号（仅适用于测试或客户端与服务端同步替换的场景）。
    #[must_use]
    pub fn with_ephemeral_field_numbers(mut self) -> Self {
        self.field_number_policy = FieldNumberPolicy::Ephemeral;
        self
    }

    /// 注册统一脱敏调用/拒绝事件发射钩子（预留给宿主桥接 `EventEmitter` 或审计管线）。
    #[must_use]
    pub fn with_event_hook(mut self, hook: impl GrpcEventHook) -> Self {
        self.event_hook = Some(Arc::new(hook));
        self
    }

    /// 注册共享引用形式的统一脱敏调用/拒绝事件发射钩子。
    #[must_use]
    pub fn with_shared_event_hook(mut self, hook: Arc<dyn GrpcEventHook>) -> Self {
        self.event_hook = Some(hook);
        self
    }

    /// 生成的 `.proto` 文本，供 `protoc` 或 `grpcurl -proto` 生成客户端。
    pub fn proto(&self) -> Option<&str> {
        self.state.as_deref().map(|state| state.proto.as_str())
    }

    /// 已构建插件对应的规范化字段编号基线 JSON，供应用检入仓库或升级基线。
    pub fn field_numbers_json(&self) -> Option<&str> {
        self.state
            .as_deref()
            .map(|state| state.field_numbers_json.as_str())
    }

    /// 基于当前注册的对外 procedure 与可选旧基线生成最新的字段编号基线 JSON，供应用检入仓库。
    pub fn export_field_numbers_json(baseline_json: Option<&str>) -> PluginResult<String> {
        let baseline = baseline_json
            .map(FieldNumbersBaseline::parse)
            .transpose()
            .map_err(PluginError::config)?;
        let generated = descriptor::generate(baseline.as_ref()).map_err(PluginError::config)?;
        Ok(generated.field_numbers_json)
    }

    /// 生成 descriptor 与 method 表；同一进程内只生成一次。
    fn generate(
        policy: &FieldNumberPolicy,
        event_hook: Option<events::SharedGrpcEventHook>,
    ) -> PluginResult<Arc<GrpcState>> {
        let baseline = match policy {
            FieldNumberPolicy::Required => {
                return Err(PluginError::config(
                    "GrpcProceduresPlugin requires a committed field-numbers baseline via `.with_field_numbers_json(...)` to keep protobuf field numbers stable across upgrades; generate an initial baseline with `GrpcProceduresPlugin::export_field_numbers_json(None)`, or opt out explicitly with `.with_ephemeral_field_numbers()` if cross-version wire compatibility is not needed",
                ));
            }
            FieldNumberPolicy::Baseline(raw) => {
                Some(FieldNumbersBaseline::parse(raw).map_err(PluginError::config)?)
            }
            FieldNumberPolicy::Ephemeral => None,
        };
        let Generated {
            file,
            wrapped,
            omittable_repeated,
            field_numbers_json,
        } = descriptor::generate(baseline.as_ref()).map_err(PluginError::config)?;
        let pool = DescriptorPool::from_file_descriptor_set(prost_types::FileDescriptorSet {
            file: vec![file.clone()],
        })
        .map_err(|error| {
            PluginError::config(format!("the generated descriptor is invalid: {error}"))
        })?;
        let service = pool
            .get_service_by_name(&format!("{PACKAGE}.{SERVICE}"))
            .ok_or_else(|| PluginError::config("the generated service is missing"))?;
        let mut table = BTreeMap::new();
        for descriptor in public_list() {
            let method = descriptor::method_name(descriptor.name);
            let found = service
                .methods()
                .find(|candidate| candidate.name() == method)
                .ok_or_else(|| PluginError::config(format!("method `{method}` is missing")))?;
            let (wrap_input, wrap_output) = wrapped.get(&method).copied().ok_or_else(|| {
                PluginError::config(format!("method `{method}` has no wrap flags"))
            })?;
            table.insert(
                method,
                Method {
                    procedure: descriptor.name,
                    input: found.input(),
                    output: found.output(),
                    wrap_input,
                    wrap_output,
                },
            );
        }
        Ok(Arc::new(GrpcState {
            methods: table,
            proto: proto_text(&file),
            field_numbers_json,
            omittable_repeated,
            event_hook,
        }))
    }
}

#[cfg(feature = "rpc-grpc")]
impl Plugin for GrpcProceduresPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.publish(ProcedureTransportEndpoint::prefix_post(format!(
            "/{PACKAGE}.{SERVICE}"
        )));
    }

    fn check_config(&self, _probe: &kxed_core::plugin::ProcessLocalProbe) -> PluginResult {
        Self::generate(&self.field_number_policy, None).map(drop)
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        self.state = Some(Self::generate(
            &self.field_number_policy,
            self.event_hook.clone(),
        )?);
        Ok(())
    }

    fn routes(&self, _config: &kxed_core::ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(vec![RouteInfo::http(
            [kxed_core::http::Method::POST],
            format!("/{PACKAGE}.{SERVICE}/{{method}}"),
        )])
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let state = self.state.clone().ok_or_else(|| {
            PluginError::config("GrpcProceduresPlugin must be built before start")
        })?;
        ctx.provide(state.clone())?;
        let router = Router::new()
            .route(
                &format!("/{PACKAGE}.{SERVICE}/{{method}}"),
                post(service::handle),
            )
            .with_state(state);
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(router)
        })
    }
}
