use axum::http::HeaderMap;
use kxed_core::Identity;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

/// 无状态加密 Cookie 验签结果：包含认证身份与可选的 Cedar 主体实体类型（如 `"Employee"`）。
pub(crate) struct VerifiedStatelessCookie {
    pub(crate) identity: Identity,
    pub(crate) principal_type: Option<String>,
}

/// 无状态加密 Cookie 身份核验接口：当本地会话与 Bearer 均未命中时，作为认证层回退解析跨应用自包含 SSO Cookie。
pub(crate) trait StatelessCookieVerifier: Send + Sync {
    fn verify<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = Option<VerifiedStatelessCookie>> + Send + 'a>>;

    /// 复查无状态身份是否仍然有效（过期、撤销钩子等）：`Some(true)` 有效，`Some(false)` 失效，`None` 表示校验依赖不可用。
    fn revalidate<'a>(
        &'a self,
        identity: &'a Identity,
    ) -> Pin<Box<dyn Future<Output = Option<bool>> + Send + 'a>> {
        let valid = !identity.is_expired_at(kxed_core::clock::now());
        Box::pin(async move { Some(valid) })
    }
}

/// 挂载在 `AppState` 与 `AuthRuntime` 之间的共享槽位，供下游插件（如 Fly SSO）在启动时登记并在停机时卸载。
#[derive(Clone, Default)]
pub(crate) struct StatelessCookieFallback {
    verifier: Arc<RwLock<Option<Arc<dyn StatelessCookieVerifier>>>>,
}

impl StatelessCookieFallback {
    #[cfg(any(feature = "livecell-fly", test))]
    pub(crate) fn install(&self, verifier: Arc<dyn StatelessCookieVerifier>) {
        if let Ok(mut slot) = self.verifier.write() {
            *slot = Some(verifier);
        }
    }

    #[cfg(feature = "livecell-fly")]
    pub(crate) fn clear(&self) {
        if let Ok(mut slot) = self.verifier.write() {
            *slot = None;
        }
    }

    pub(crate) async fn verify(&self, headers: &HeaderMap) -> Option<VerifiedStatelessCookie> {
        let verifier = self.verifier.read().ok().and_then(|slot| slot.clone())?;
        verifier.verify(headers).await
    }

    pub(crate) async fn revalidate(&self, identity: &Identity) -> Option<bool> {
        let verifier = self.verifier.read().ok().and_then(|slot| slot.clone());
        match verifier {
            Some(verifier) => verifier.revalidate(identity).await,
            None => Some(!identity.is_expired_at(kxed_core::clock::now())),
        }
    }
}
