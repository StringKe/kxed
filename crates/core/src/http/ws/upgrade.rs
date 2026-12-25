//! RFC 6455 WebSocket 握手提取器、传输层升级驱动接口与 `Sec-WebSocket-Accept` 派生。

use super::{WebSocket, derive_ws_accept_key};
use crate::handler::AppErr;
use crate::http::body::{Body, Response};
use crate::http::extract::FromRequestParts;
use crate::http::response::IntoResponse;
use base64::Engine;
use futures_util::future::BoxFuture;
use http::header::{
    CONNECTION, HeaderName, HeaderValue, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY,
    SEC_WEBSOCKET_PROTOCOL, SEC_WEBSOCKET_VERSION, UPGRADE,
};
use http::request::Parts;
use http::{HeaderMap, Method, StatusCode};
use parking_lot::Mutex;
use std::fmt;
use std::future::Future;
use std::sync::Arc;

/// 传递给底层升级驱动的配置参数。
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct WsUpgradeConfig {
    pub selected_protocol: Option<String>,
    pub max_message_size: usize,
    pub max_frame_size: usize,
}

type WsUpgradeCallback = Box<dyn FnOnce(WebSocket) -> BoxFuture<'static, ()> + Send + 'static>;
type WsUpgradeSpawnerFn = Box<dyn FnOnce(WsUpgradeConfig, WsUpgradeCallback) + Send + 'static>;
type WsUpgradeExtractorFn = fn(&mut http::Extensions) -> Option<WsUpgradeSpawner>;

/// 已绑定具体连接升级句柄的 WebSocket 启动器。
pub struct WsUpgradeSpawner(WsUpgradeSpawnerFn);

impl WsUpgradeSpawner {
    pub fn new<F>(f: F) -> Self
    where
        F: FnOnce(WsUpgradeConfig, WsUpgradeCallback) + Send + 'static,
    {
        Self(Box::new(f))
    }

    fn spawn(self, config: WsUpgradeConfig, callback: WsUpgradeCallback) {
        (self.0)(config, callback);
    }
}

/// 传输层注入请求扩展的 WebSocket 升级驱动：生产路径经 [`Self::from_extractor`] 零分配按需取出底层升级句柄，测试路径可直接经 [`Self::new`] 绑定单次回调。
#[derive(Clone)]
pub struct WsUpgradeDriver(WsUpgradeDriverKind);

#[derive(Clone)]
enum WsUpgradeDriverKind {
    Extractor(WsUpgradeExtractorFn),
    Ready(Arc<Mutex<Option<WsUpgradeSpawner>>>),
}

impl fmt::Debug for WsUpgradeDriver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsUpgradeDriver").finish_non_exhaustive()
    }
}

impl WsUpgradeDriver {
    pub fn from_extractor(extractor: WsUpgradeExtractorFn) -> Self {
        Self(WsUpgradeDriverKind::Extractor(extractor))
    }

    pub fn new<F>(f: F) -> Self
    where
        F: FnOnce(WsUpgradeConfig, WsUpgradeCallback) + Send + 'static,
    {
        Self(WsUpgradeDriverKind::Ready(Arc::new(Mutex::new(Some(
            WsUpgradeSpawner::new(f),
        )))))
    }

    fn bind(self, extensions: &mut http::Extensions) -> Option<WsUpgradeSpawner> {
        match self.0 {
            WsUpgradeDriverKind::Extractor(extractor) => extractor(extensions),
            WsUpgradeDriverKind::Ready(spawner) => spawner.lock().take(),
        }
    }
}

/// RFC 6455 WebSocket 握手请求提取器，支持通过 [`WsUpgrade::on_upgrade`] 接管连接并交出 [`WebSocket`]。
pub struct WsUpgrade {
    sec_websocket_key: String,
    requested_protocols: Vec<String>,
    selected_protocol: Option<String>,
    max_message_size: usize,
    max_frame_size: usize,
    spawner: Option<WsUpgradeSpawner>,
}

impl fmt::Debug for WsUpgrade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsUpgrade")
            .field("requested_protocols", &self.requested_protocols)
            .field("selected_protocol", &self.selected_protocol)
            .field("max_message_size", &self.max_message_size)
            .field("max_frame_size", &self.max_frame_size)
            .field("has_driver", &self.spawner.is_some())
            .finish_non_exhaustive()
    }
}

impl WsUpgrade {
    pub const DEFAULT_MAX_MESSAGE_SIZE: usize = 64 * 1024 * 1024;
    pub const DEFAULT_MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;
    pub const DEFAULT_MAX_PAYLOAD: usize = Self::DEFAULT_MAX_MESSAGE_SIZE;

    pub fn sec_websocket_key(&self) -> &str {
        &self.sec_websocket_key
    }

    pub fn requested_protocols(&self) -> &[String] {
        &self.requested_protocols
    }

    pub fn selected_protocol(&self) -> Option<&str> {
        self.selected_protocol.as_deref()
    }

    pub fn max_message_size(&self) -> usize {
        self.max_message_size
    }

    pub fn max_frame_size(&self) -> usize {
        self.max_frame_size
    }

    /// 按服务端偏好顺序挑选第一个客户端也请求的非 `bearer.*` 子协议。
    pub fn protocols<'a>(mut self, supported: impl IntoIterator<Item = &'a str>) -> Self {
        self.selected_protocol = supported
            .into_iter()
            .find(|proto| {
                !proto.starts_with("bearer.")
                    && self
                        .requested_protocols
                        .iter()
                        .any(|req| req.as_str() == *proto)
            })
            .map(str::to_owned);
        self
    }

    pub fn with_max_message_size(mut self, max: usize) -> Self {
        self.max_message_size = max;
        self
    }

    pub fn with_max_frame_size(mut self, max: usize) -> Self {
        self.max_frame_size = max;
        self
    }

    /// 按 RFC 6455 计算 `Sec-WebSocket-Accept` 并返回 `101 Switching Protocols`；
    /// 底层连接未注入 [`WsUpgradeDriver`] 时返回 `500 Internal Server Error`，避免静默丢弃回调。
    pub fn on_upgrade<F, Fut>(mut self, callback: F) -> Response
    where
        F: FnOnce(WebSocket) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let Some(spawner) = self.spawner.take() else {
            return AppErr::internal(
                "WebSocket upgrade driver is not available on this connection",
            )
            .into_response();
        };
        let accept = derive_ws_accept_key(self.sec_websocket_key.as_bytes());
        let response = self.accept_response(&accept);
        let config = WsUpgradeConfig {
            selected_protocol: self.selected_protocol,
            max_message_size: self.max_message_size,
            max_frame_size: self.max_frame_size,
        };
        spawner.spawn(config, Box::new(move |socket| Box::pin(callback(socket))));
        response
    }

    /// 生成 RFC 6455 `101 Switching Protocols` 握手响应（带 `Sec-WebSocket-Accept`）。
    pub fn accept_response(&self, accept_key: &str) -> Response {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        let headers = res.headers_mut();
        headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
        headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
        if let Ok(val) = HeaderValue::from_str(accept_key) {
            headers.insert(SEC_WEBSOCKET_ACCEPT, val);
        }
        if let Some(proto) = &self.selected_protocol
            && let Ok(val) = HeaderValue::from_str(proto)
        {
            headers.insert(SEC_WEBSOCKET_PROTOCOL, val);
        }
        res
    }
}

/// 检查请求头是否构成 WebSocket 升级意图（多值/逗号分隔 token 解析）。
pub fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    header_has_token(headers, &UPGRADE, "websocket")
        && header_has_token(headers, &CONNECTION, "upgrade")
}

fn header_has_token(headers: &HeaderMap, name: &HeaderName, target: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case(target))
}

fn single_header<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Result<&'a str, AppErr> {
    let mut values = headers.get_all(name).iter();
    let Some(first) = values.next() else {
        return Err(
            AppErr::new(StatusCode::BAD_REQUEST, format!("missing `{name}` header"))
                .with_code("invalid_websocket_upgrade"),
        );
    };
    if values.next().is_some() {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            format!("duplicate `{name}` header"),
        )
        .with_code("invalid_websocket_upgrade"));
    }
    first.to_str().map(str::trim).map_err(|_| {
        AppErr::new(StatusCode::BAD_REQUEST, format!("invalid `{name}` header"))
            .with_code("invalid_websocket_upgrade")
    })
}

impl<S: Send + Sync> FromRequestParts<S> for WsUpgrade {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if parts.method != Method::GET {
            return Err(AppErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "WebSocket upgrade requires GET",
            )
            .with_code("invalid_websocket_upgrade"));
        }
        if !is_websocket_upgrade(&parts.headers) {
            return Err(AppErr::new(
                StatusCode::UPGRADE_REQUIRED,
                "missing WebSocket upgrade headers",
            )
            .with_code("invalid_websocket_upgrade"));
        }
        let version = single_header(&parts.headers, &SEC_WEBSOCKET_VERSION)?;
        if version != "13" {
            return Err(
                AppErr::new(StatusCode::BAD_REQUEST, "unsupported Sec-WebSocket-Version")
                    .with_code("invalid_websocket_upgrade"),
            );
        }
        let key = single_header(&parts.headers, &SEC_WEBSOCKET_KEY)?;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(key)
            .map_err(|_| {
                AppErr::new(StatusCode::BAD_REQUEST, "invalid Sec-WebSocket-Key")
                    .with_code("invalid_websocket_upgrade")
            })?;
        if decoded.len() != 16 {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "Sec-WebSocket-Key must decode to 16 bytes",
            )
            .with_code("invalid_websocket_upgrade"));
        }
        let requested_protocols = parts
            .headers
            .get_all(SEC_WEBSOCKET_PROTOCOL)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let spawner = parts
            .extensions
            .remove::<WsUpgradeDriver>()
            .and_then(|driver| driver.bind(&mut parts.extensions));
        Ok(Self {
            sec_websocket_key: key.to_owned(),
            requested_protocols,
            selected_protocol: None,
            max_message_size: Self::DEFAULT_MAX_MESSAGE_SIZE,
            max_frame_size: Self::DEFAULT_MAX_FRAME_SIZE,
            spawner,
        })
    }
}
