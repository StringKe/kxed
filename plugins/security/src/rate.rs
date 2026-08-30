use crate::TrustedProxyConfig;
use axum::http::header::FORWARDED;
use axum::http::{Request, StatusCode};
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use tower_governor::errors::GovernorError;
use tower_governor::key_extractor::{KeyExtractor, SmartIpKeyExtractor};

const MAX_FORWARDED_HEADER_BYTES: usize = 2_048;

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
        if !forwarded_headers_are_bounded(request) {
            return Err(unavailable());
        }
        let address = SmartIpKeyExtractor
            .extract(request)
            .map_err(|_| unavailable())?;
        let hash = self.hash_builder.hash_one(address);
        Ok((hash % u64::from(self.buckets)) as u32)
    }
}

fn forwarded_headers_are_bounded<T>(request: &Request<T>) -> bool {
    let headers = request.headers();
    ["x-forwarded-for", "x-real-ip", FORWARDED.as_str()]
        .into_iter()
        .flat_map(|name| headers.get_all(name).iter())
        .try_fold(0_usize, |total, value| {
            total
                .checked_add(value.as_bytes().len())
                .filter(|total| *total <= MAX_FORWARDED_HEADER_BYTES)
        })
        .is_some()
}

fn unavailable() -> GovernorError {
    GovernorError::Other {
        code: StatusCode::SERVICE_UNAVAILABLE,
        msg: None,
        headers: None,
    }
}
