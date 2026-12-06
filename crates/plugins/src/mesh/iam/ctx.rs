use crate::mesh::ctx::AppCtxMesh;
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::hub::MeshIamHub;
use crate::mesh::iam::spoke::MeshIamSpoke;
use crate::mesh::iam::types::ResolvedAccess;
use kxed_core::AppCtx;
use std::future::Future;

/// 从任意持有 [`AppCtx`] 的上下文访问 `mesh-iam` 总台/子站句柄与快捷鉴权方法。
pub trait AppCtxMeshIam {
    /// 获取本实例装配的 [`MeshIamHub`] 总台句柄。
    fn iam_hub(&self) -> Result<MeshIamHub, IamError>;

    /// 获取本实例装配的 [`MeshIamSpoke`] 子站句柄。
    fn iam_spoke(&self) -> Result<MeshIamSpoke, IamError>;

    /// 单组织默认便捷方法：解析主体在默认组织（`"default"`）下对本应用的访问权限。
    fn resolve_mesh_access(
        &self,
        user_id: &str,
    ) -> impl Future<Output = Result<ResolvedAccess, IamError>> + Send;

    /// 多租户便捷方法：解析主体在指定租户下对本应用的访问权限。
    fn resolve_mesh_access_in_tenant(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> impl Future<Output = Result<ResolvedAccess, IamError>> + Send;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxMeshIam for C {
    fn iam_hub(&self) -> Result<MeshIamHub, IamError> {
        self.as_ref()
            .state::<MeshIamHub>()
            .map(|hub| (*hub).clone())
            .ok_or(IamError::NotRegistered { role: "hub" })
    }

    fn iam_spoke(&self) -> Result<MeshIamSpoke, IamError> {
        self.as_ref()
            .state::<MeshIamSpoke>()
            .map(|spoke| (*spoke).clone())
            .ok_or(IamError::NotRegistered { role: "spoke" })
    }

    fn resolve_mesh_access(
        &self,
        user_id: &str,
    ) -> impl Future<Output = Result<ResolvedAccess, IamError>> + Send {
        let spoke = self.iam_spoke();
        let mesh = self.as_ref().mesh();
        let user_id = user_id.to_owned();
        async move {
            let spoke = spoke?;
            spoke.resolve(&mesh, &user_id).await
        }
    }

    fn resolve_mesh_access_in_tenant(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> impl Future<Output = Result<ResolvedAccess, IamError>> + Send {
        let spoke = self.iam_spoke();
        let mesh = self.as_ref().mesh();
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        async move {
            let spoke = spoke?;
            spoke.resolve_in_tenant(&mesh, &user_id, &tenant_id).await
        }
    }
}
