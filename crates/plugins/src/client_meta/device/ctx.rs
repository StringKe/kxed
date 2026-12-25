use crate::client_meta::device::{ClientHints, DeviceDetector, DeviceInfo};
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::{HeaderMap, request::Parts};
use kxed_core::{AppCtx, AppErr};
use std::convert::Infallible;
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文访问设备识别器；未注册 [`ClientMetaPlugin`](crate::client_meta::ClientMetaPlugin) 时返回 500 `state_not_registered`。
pub trait AppCtxDevice {
    /// 获取当前应用注册的 [`DeviceDetector`] 句柄。
    fn device_detector(&self) -> Result<Arc<DeviceDetector>, AppErr>;

    /// 便捷方法：直接解析单条 `User-Agent` 字符串。
    fn detect_user_agent(&self, user_agent: &str) -> Result<DeviceInfo, AppErr>;

    /// 便捷方法：从 HTTP 请求头提取 `User-Agent` 与 `Sec-CH-UA*` Client Hints 并融合识别。
    fn detect_headers(&self, headers: &HeaderMap) -> Result<DeviceInfo, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxDevice for C {
    #[track_caller]
    fn device_detector(&self) -> Result<Arc<DeviceDetector>, AppErr> {
        self.as_ref().require_state::<DeviceDetector>()
    }

    #[track_caller]
    fn detect_user_agent(&self, user_agent: &str) -> Result<DeviceInfo, AppErr> {
        Ok(self.device_detector()?.detect_user_agent(user_agent))
    }

    #[track_caller]
    fn detect_headers(&self, headers: &HeaderMap) -> Result<DeviceInfo, AppErr> {
        Ok(self.device_detector()?.detect_headers(headers))
    }
}

/// 从当前 HTTP 请求头自动解析 [`DeviceInfo`]（融合 `User-Agent` 与 `Sec-CH-UA*` Client Hints）。
impl<S: Send + Sync> FromRequestParts<S> for DeviceInfo {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        let ctx = AppCtx::from_extensions(&parts.extensions)?;
        ctx.detect_headers(&parts.headers)
    }
}

/// 从当前 HTTP 请求头直接提取结构化 [`ClientHints`]，不依赖插件注册。
impl<S: Send + Sync> FromRequestParts<S> for ClientHints {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Infallible> {
        Ok(ClientHints::from_headers(&parts.headers))
    }
}
