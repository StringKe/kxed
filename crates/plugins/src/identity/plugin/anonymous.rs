//! 装配阶段登记标准路由的匿名放行路径。

use super::IdentityPlugin;
use crate::auth::AnonymousPaths;
use crate::identity::config::IdentityConfig;
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::MemoryIdentityStore;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::plugin::{PluginError, PluginResult};
use std::sync::Arc;

impl IdentityPlugin {
    /// 放行清单要在装配阶段定下来，这时还没有真正的存储与密钥，所以用一个临时服务算出来。
    pub(super) fn register_anonymous_paths(
        &self,
        anonymous: &AnonymousPaths,
        config: IdentityConfig,
    ) -> PluginResult {
        let raw_dummy: [u8; 64] =
            std::array::from_fn(|i| (i as u8).wrapping_mul(31).wrapping_add(17));
        let dummy =
            AppKey::from_bytes(&raw_dummy).map_err(|e| PluginError::config(e.to_string()))?;
        let service = IdentityService::new(
            Arc::new(MemoryIdentityStore::new()),
            config,
            AppKeyRing::new(dummy, None),
        )
        .map_err(|e| PluginError::config(e.to_string()))?;
        let handle = IdentityHandle::new(self.with_verifiers(service));
        let routes = self.build_routes(handle, None);
        for (method, path) in routes.public_anonymous_paths() {
            anonymous.register_method_exact(method, &path)?;
        }
        if let Some(oauth_prefix) = routes.public_oauth_prefix() {
            anonymous.register(&oauth_prefix)?;
        }
        Ok(())
    }

    /// 装配与启动两个阶段用同一组验证器，放行清单才会与实际挂载的路由一致。
    pub(super) fn with_verifiers(&self, mut service: IdentityService) -> IdentityService {
        if let Some(verifier) = &self.oauth_verifier {
            service = service.with_oauth_verifier(Arc::clone(verifier));
        }
        if let Some(verifier) = &self.passkey_verifier {
            service = service.with_passkey_verifier(Arc::clone(verifier));
        }
        service
    }
}
