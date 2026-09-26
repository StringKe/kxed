use crate::TrustedProxyConfig;
use axum::http::{Request, StatusCode};
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use tower_governor::errors::GovernorError;
use tower_governor::key_extractor::{KeyExtractor, SmartIpKeyExtractor};

const MAX_FORWARDED_HEADER_BYTES: usize = 2_048;
const FORWARDED_HEADERS: [&str; 3] = ["x-forwarded-for", "x-real-ip", "forwarded"];

#[derive(Clone)]
pub(crate) struct BoundedForwardedKey {
    buckets: u32,
    hash_builder: RandomState,
}

impl BoundedForwardedKey {
    pub(crate) fn new(config: &TrustedProxyConfig) -> Self {
        Self {
            buckets: config.rate_key_buckets,
            hash_builder: RandomState::new(),
        }
    }
}

impl KeyExtractor for BoundedForwardedKey {
    type Key = u32;

    fn extract<T>(&self, request: &Request<T>) -> Result<Self::Key, GovernorError> {
        let probe = forwarded_headers_only(request).ok_or_else(unavailable)?;
        let address = SmartIpKeyExtractor
            .extract(&probe)
            .map_err(|_| unavailable())?;
        let hash = self.hash_builder.hash_one(address);
        Ok((hash % u64::from(self.buckets)) as u32)
    }
}

// SmartIpKeyExtractor 在 header 缺失或无法解析时回落到 ConnectInfo，会把全部请求并到代理 IP 一个 key；
// probe 不带 extensions，让来源 header 失效时按合同返回 503。
fn forwarded_headers_only<T>(request: &Request<T>) -> Option<Request<()>> {
    let mut probe = Request::new(());
    let mut total = 0_usize;
    for name in FORWARDED_HEADERS {
        for value in request.headers().get_all(name) {
            total = total
                .checked_add(value.as_bytes().len())
                .filter(|total| *total <= MAX_FORWARDED_HEADER_BYTES)?;
            probe.headers_mut().append(name, value.clone());
        }
    }
    Some(probe)
}

fn unavailable() -> GovernorError {
    GovernorError::Other {
        code: StatusCode::SERVICE_UNAVAILABLE,
        msg: None,
        headers: None,
    }
}
