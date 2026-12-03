use crate::mesh::client::{MeshClient, MeshRuntime};
use kxed_core::AppCtx;

/// 从任意持有 [`AppCtx`] 的上下文访问内网双向对等互联客户端 [`MeshClient`]。
pub trait AppCtxMesh {
    /// 返回绑定当前请求上下文（`x-request-id` / `traceparent`）的 [`MeshClient`]。
    fn mesh(&self) -> MeshClient;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxMesh for C {
    fn mesh(&self) -> MeshClient {
        let ctx = self.as_ref();
        let runtime = ctx.state::<MeshRuntime>();
        MeshClient::new(runtime, ctx)
    }
}
