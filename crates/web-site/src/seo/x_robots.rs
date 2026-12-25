use kxed_core::http::HeaderValue;
use kxed_core::http::header::{HeaderName, InvalidHeaderValue};
use kxed_core::http::middleware::{BoxHttpService, Middleware};

const X_ROBOTS_TAG: HeaderName = HeaderName::from_static("x-robots-tag");

/// `X-Robots-Tag` 响应头辅助，便于对非公开路由、接口或预发环境声明索引限制。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XRobotsTag(HeaderValue);

impl XRobotsTag {
    pub fn new(directives: impl AsRef<str>) -> Result<Self, InvalidHeaderValue> {
        HeaderValue::from_str(directives.as_ref()).map(Self)
    }

    pub fn noindex() -> Self {
        Self(HeaderValue::from_static("noindex"))
    }

    pub fn noindex_nofollow() -> Self {
        Self(HeaderValue::from_static("noindex, nofollow"))
    }

    pub fn none() -> Self {
        Self(HeaderValue::from_static("none"))
    }

    pub fn as_header_value(&self) -> &HeaderValue {
        &self.0
    }

    /// 构造可挂载到 `kxed_core::http::Router` / `kxed::http::Router` 的中间件层。
    pub fn layer(self) -> XRobotsTagLayer {
        XRobotsTagLayer { value: self.0 }
    }
}

/// 为下游所有响应附加 `X-Robots-Tag` 头的原生中间件。
#[derive(Clone, Debug)]
pub struct XRobotsTagLayer {
    value: HeaderValue,
}

impl Middleware for XRobotsTagLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let value = self.value.clone();
        BoxHttpService::from_fn(move |request| {
            let next = next.clone();
            let value = value.clone();
            async move {
                let mut response = next.call(request).await;
                response.headers_mut().insert(X_ROBOTS_TAG, value);
                response
            }
        })
    }
}
