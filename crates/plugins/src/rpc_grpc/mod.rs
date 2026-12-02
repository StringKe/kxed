//! procedure 的 gRPC 适配器：describe 文档生成 descriptor 与 `.proto` 文本，动态 service 挂进 HTTP 路由。
//! 一个 package、一个 service，每个对外 procedure 一个 method；授权、校验、限流、幂等与错误码走 `kxed-runtime::procedure` 的 `Session`。

mod descriptor;
mod service;

use crate::rpc_grpc::descriptor::{proto_text, Generated, PACKAGE, SERVICE};
use axum::routing::post;
use axum::Router;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use kxed_runtime::procedure::{public_list, ProcedureTransportEndpoint};
use prost_reflect::{DescriptorPool, MessageDescriptor};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 一个 method 到 procedure 的映射与两端的消息描述。
pub(crate) struct Method {
    pub procedure: &'static str,
    pub input: MessageDescriptor,
    pub output: MessageDescriptor,
    pub wrap_input: bool,
    pub wrap_output: bool,
}

/// 插件挂载后 handler 读的只读状态：method 表、生成的 `.proto` 文本与可省略 repeated 字段表。
pub(crate) struct GrpcState {
    pub methods: BTreeMap<String, Method>,
    pub proto: String,
    pub omittable_repeated: BTreeMap<String, BTreeSet<String>>,
}

/// `GrpcProceduresPlugin::new()` 注册 `POST /kxed.rpc.Kxed/{method}`。
/// 自有的 `.proto` 仍用 `kxed::grpc::GrpcRoutes`，两者走不同路径，互不影响。
pub struct GrpcProceduresPlugin {
    state: Option<Arc<GrpcState>>,
}

impl Default for GrpcProceduresPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GrpcProceduresPlugin {
    /// 创建默认 gRPC procedure 服务插件实例。
    pub fn new() -> Self {
        Self { state: None }
    }

    /// 生成的 `.proto` 文本，供 `protoc` 或 `grpcurl -proto` 生成客户端。
    pub fn proto(&self) -> Option<&str> {
        self.state.as_deref().map(|state| state.proto.as_str())
    }

    /// 生成 descriptor 与 method 表；同一进程内只生成一次。
    fn generate() -> PluginResult<Arc<GrpcState>> {
        let Generated {
            file,
            wrapped,
            omittable_repeated,
        } = descriptor::generate().map_err(PluginError::config)?;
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
            omittable_repeated,
        }))
    }
}

impl Plugin for GrpcProceduresPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.publish(ProcedureTransportEndpoint::prefix_post(format!(
            "/{PACKAGE}.{SERVICE}"
        )));
    }

    fn check_config(&self, _probe: &kxed_core::plugin::ProcessLocalProbe) -> PluginResult {
        Self::generate().map(drop)
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        self.state = Some(Self::generate()?);
        Ok(())
    }

    fn routes(&self, _config: &kxed_core::ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(vec![RouteInfo::http(
            [axum::http::Method::POST],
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
