//! 请求到达边缘时用的协议。SecurityPlugin 按 `security.trusted_proxy` 采信 `X-Forwarded-Proto` 后写进请求扩展，没有它时看进程内 TLS listener 写入的 `Scheme::HTTPS`，两者都没有就是明文 HTTP；业务代码不自己读转发头。

use crate::http::Extensions;
use crate::http::extract::FromRequestParts;
use crate::http::request::Parts;
use crate::http::uri::Scheme;
use std::convert::Infallible;

/// 发起请求的客户端实际使用的协议，用来拼绝对地址、决定 cookie 的 `Secure` 或跳转目标。
/// 客户端在 URI 或 `X-Forwarded-Proto` 里自称的值不算，除非连接对端是可信代理。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RequestScheme {
    Http,
    Https,
}

impl RequestScheme {
    /// 与提取器同一结论，供只拿到扩展的入口使用。
    pub fn from_extensions(extensions: &Extensions) -> Self {
        extensions.get::<Self>().copied().unwrap_or_else(|| {
            if extensions.get::<Scheme>() == Some(&Scheme::HTTPS) {
                Self::Https
            } else {
                Self::Http
            }
        })
    }

    pub fn is_https(self) -> bool {
        self == Self::Https
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

impl std::fmt::Display for RequestScheme {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestScheme {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::from_extensions(&parts.extensions))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Request;

    async fn extract(configure: impl FnOnce(&mut Extensions)) -> RequestScheme {
        let mut request = ::http::Request::new(());
        configure(request.extensions_mut());
        let mut parts = request.into_parts().0;
        <RequestScheme as FromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_resolved_scheme_wins_then_the_tls_listener_then_plain_http() {
        assert_eq!(extract(|_| {}).await, RequestScheme::Http);
        assert_eq!(
            extract(|extensions| {
                extensions.insert(Scheme::HTTPS);
            })
            .await,
            RequestScheme::Https
        );
        let resolved = extract(|extensions| {
            extensions.insert(Scheme::HTTPS);
            extensions.insert(RequestScheme::Http);
        })
        .await;
        assert_eq!(resolved, RequestScheme::Http);
        assert_eq!(RequestScheme::Https.to_string(), "https");
        assert!(RequestScheme::Https.is_https() && !RequestScheme::Http.is_https());
    }
}
