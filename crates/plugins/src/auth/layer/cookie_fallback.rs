use axum::http::HeaderMap;
use kxed_core::Identity;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

/// 无状态加密 Cookie 身份核验接口：当本地会话与 Bearer 均未命中时，作为认证层回退解析跨应用自包含 SSO Cookie。
pub(crate) trait StatelessCookieVerifier: Send + Sync {
    fn verify<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = Option<Identity>> + Send + 'a>>;
}

/// 挂载在 `AppState` 与 `AuthRuntime` 之间的共享槽位，供下游插件（如 Fly SSO）在启动时登记并在停机时卸载。
#[derive(Clone, Default)]
pub(crate) struct StatelessCookieFallback {
    verifier: Arc<RwLock<Option<Arc<dyn StatelessCookieVerifier>>>>,
}

impl StatelessCookieFallback {
    #[cfg(feature = "livecell-fly")]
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

    pub(crate) async fn verify(&self, headers: &HeaderMap) -> Option<Identity> {
        let verifier = self.verifier.read().ok().and_then(|slot| slot.clone())?;
        verifier.verify(headers).await
    }
}
