//! 按 `(proxy_url, no_proxy, connect_timeout, redirect, protocol_retry, public_only)` 缓存的动态 `reqwest::Client` 池。
//! 代理地址非法或与 `only_public_targets` 同时开启时一律 fail-closed 拒绝，绝不静默降级直连。

use super::redirect::RedirectPolicy;
use super::targets::PublicOnly;
use crate::http_client::HttpClientError;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_runtime::http_client::{OutboundHttpOptions, ProtocolRetryPolicy, client_builder};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

const MAX_CACHED_CLIENTS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ClientPoolKey {
    pub proxy_url: Option<String>,
    pub no_proxy: bool,
    pub connect_timeout: Duration,
    pub redirect: RedirectPolicy,
    pub protocol_retry: ProtocolRetryPolicy,
    pub public_only: bool,
}

pub(super) struct ClientPoolCache {
    user_agent: String,
    #[cfg(feature = "testing")]
    http2_prior_knowledge: bool,
    entries: Mutex<VecDeque<(ClientPoolKey, reqwest::Client)>>,
}

impl ClientPoolCache {
    pub(super) fn new(user_agent: String) -> Self {
        Self {
            user_agent,
            #[cfg(feature = "testing")]
            http2_prior_knowledge: false,
            entries: Mutex::new(VecDeque::new()),
        }
    }

    #[cfg(feature = "testing")]
    pub(super) fn new_http2_prior_knowledge(user_agent: String) -> Self {
        Self {
            user_agent,
            http2_prior_knowledge: true,
            entries: Mutex::new(VecDeque::new()),
        }
    }

    pub(super) fn get_or_build(
        &self,
        key: ClientPoolKey,
        target: &str,
    ) -> Result<reqwest::Client, HttpClientError> {
        if key.public_only && key.proxy_url.is_some() {
            return Err(HttpClientError::InvalidRequest {
                target: target.to_owned(),
                reason: "proxy cannot be combined with only_public_targets".to_owned(),
            });
        }
        if key.no_proxy && key.proxy_url.is_some() {
            return Err(HttpClientError::InvalidRequest {
                target: target.to_owned(),
                reason: "proxy cannot be combined with no_proxy".to_owned(),
            });
        }
        if let Some(proxy_url) = &key.proxy_url {
            validate_proxy_url(proxy_url, target)?;
        }
        {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = guard.iter().position(|(existing, _)| existing == &key) {
                let entry = guard.remove(pos).expect("position verified");
                let client = entry.1.clone();
                guard.push_back(entry);
                return Ok(client);
            }
        }
        let client = build_variant(
            &self.user_agent,
            #[cfg(feature = "testing")]
            self.http2_prior_knowledge,
            &key,
            target,
        )?;
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard.iter().position(|(existing, _)| existing == &key) {
            let entry = guard.remove(pos).expect("position verified");
            let existing = entry.1.clone();
            guard.push_back(entry);
            return Ok(existing);
        }
        if guard.len() >= MAX_CACHED_CLIENTS {
            guard.pop_front();
        }
        guard.push_back((key, client.clone()));
        Ok(client)
    }

    /// 用例放入带解析覆盖的客户端，之后同一 key 的请求复用它。
    #[cfg(test)]
    pub(super) fn seed(&self, key: ClientPoolKey, client: reqwest::Client) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.push_back((key, client));
    }

    #[cfg(test)]
    pub(super) fn cached_len(&self) -> usize {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

fn validate_proxy_url(raw: &str, target: &str) -> Result<(), HttpClientError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed != raw {
        return Err(HttpClientError::InvalidRequest {
            target: target.to_owned(),
            reason: "proxy url must be non-empty without surrounding whitespace".to_owned(),
        });
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|err| HttpClientError::InvalidRequest {
        target: target.to_owned(),
        reason: format!("invalid proxy url: {err}"),
    })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(HttpClientError::InvalidRequest {
            target: target.to_owned(),
            reason: "proxy url must use http or https with a host".to_owned(),
        });
    }
    Ok(())
}

pub(super) fn build_default_pair(
    connect_timeout: Duration,
    user_agent: &str,
    #[cfg(feature = "testing")] http2_prior_knowledge: bool,
) -> PluginResult<(reqwest::Client, reqwest::Client)> {
    let options = OutboundHttpOptions::default()
        .with_connect_timeout(connect_timeout)
        .with_user_agent(user_agent);
    let make = || {
        let builder =
            client_builder(&options).redirect(RedirectPolicy::SameOrigin.to_reqwest_policy(false));
        #[cfg(feature = "testing")]
        if http2_prior_knowledge {
            return builder.http2_prior_knowledge();
        }
        builder
    };
    // 经代理时 resolver 只看到代理地址，判定不了目标，所以只放行公网的连接池直连。
    let public = make().dns_resolver(PublicOnly).no_proxy();
    let wrap = |res: reqwest::Result<reqwest::Client>| {
        res.map_err(|error| PluginError::from(format!("http_client could not be built: {error}")))
    };
    Ok((wrap(make().build())?, wrap(public.build())?))
}

fn build_variant(
    user_agent: &str,
    #[cfg(feature = "testing")] http2_prior_knowledge: bool,
    key: &ClientPoolKey,
    target: &str,
) -> Result<reqwest::Client, HttpClientError> {
    let builder = variant_builder(user_agent, key, target)?;
    #[cfg(feature = "testing")]
    let builder = if http2_prior_knowledge {
        builder.http2_prior_knowledge()
    } else {
        builder
    };
    builder
        .build()
        .map_err(|err| HttpClientError::InvalidRequest {
            target: target.to_owned(),
            reason: format!("could not build outbound http client variant: {err}"),
        })
}

/// 变体池的构造步骤；单独成函数供用例在同一份配置上追加按名解析覆盖。
pub(super) fn variant_builder(
    user_agent: &str,
    key: &ClientPoolKey,
    target: &str,
) -> Result<reqwest::ClientBuilder, HttpClientError> {
    let options = OutboundHttpOptions::default()
        .with_connect_timeout(key.connect_timeout)
        .with_user_agent(user_agent)
        .with_protocol_retry(key.protocol_retry);
    let redirect = key.redirect.to_reqwest_policy(key.public_only);
    let mut builder = client_builder(&options).redirect(redirect);
    if key.public_only {
        builder = builder.dns_resolver(PublicOnly).no_proxy();
    } else if key.no_proxy {
        builder = builder.no_proxy();
    } else if let Some(proxy_url) = &key.proxy_url {
        let proxy =
            reqwest::Proxy::all(proxy_url).map_err(|err| HttpClientError::InvalidRequest {
                target: target.to_owned(),
                reason: format!("invalid proxy configuration: {err}"),
            })?;
        builder = builder.proxy(proxy);
    }
    Ok(builder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_by_proxy_timeout_and_redirect_and_rejects_bad_proxy() {
        let cache = ClientPoolCache::new("kxed-test/1".to_owned());
        let key_a = ClientPoolKey {
            proxy_url: Some("http://127.0.0.1:8888".to_owned()),
            no_proxy: false,
            connect_timeout: Duration::from_secs(3),
            redirect: RedirectPolicy::None,
            protocol_retry: ProtocolRetryPolicy::Default,
            public_only: false,
        };
        assert!(cache.get_or_build(key_a.clone(), "GET a").is_ok());
        assert!(cache.get_or_build(key_a, "GET a").is_ok());
        assert_eq!(cache.cached_len(), 1);

        let key_no_proxy = ClientPoolKey {
            proxy_url: None,
            no_proxy: true,
            connect_timeout: Duration::from_secs(3),
            redirect: RedirectPolicy::None,
            protocol_retry: ProtocolRetryPolicy::Default,
            public_only: false,
        };
        assert!(cache.get_or_build(key_no_proxy, "GET a").is_ok());
        assert_eq!(cache.cached_len(), 2);

        let key_never_retry = ClientPoolKey {
            proxy_url: None,
            no_proxy: true,
            connect_timeout: Duration::from_secs(3),
            redirect: RedirectPolicy::None,
            protocol_retry: ProtocolRetryPolicy::Never,
            public_only: false,
        };
        assert!(cache.get_or_build(key_never_retry.clone(), "GET a").is_ok());
        assert!(cache.get_or_build(key_never_retry, "GET a").is_ok());
        assert_eq!(cache.cached_len(), 3);

        let bad_scheme = ClientPoolKey {
            proxy_url: Some("ftp://127.0.0.1:8888".to_owned()),
            no_proxy: false,
            connect_timeout: Duration::from_secs(3),
            redirect: RedirectPolicy::SameOrigin,
            protocol_retry: ProtocolRetryPolicy::Default,
            public_only: false,
        };
        assert!(matches!(
            cache.get_or_build(bad_scheme, "GET a"),
            Err(HttpClientError::InvalidRequest { .. })
        ));

        let conflict = ClientPoolKey {
            proxy_url: Some("http://127.0.0.1:8888".to_owned()),
            no_proxy: false,
            connect_timeout: Duration::from_secs(3),
            redirect: RedirectPolicy::SameOrigin,
            protocol_retry: ProtocolRetryPolicy::Default,
            public_only: true,
        };
        assert!(matches!(
            cache.get_or_build(conflict, "GET a"),
            Err(HttpClientError::InvalidRequest { .. })
        ));

        let no_proxy_conflict = ClientPoolKey {
            proxy_url: Some("http://127.0.0.1:8888".to_owned()),
            no_proxy: true,
            connect_timeout: Duration::from_secs(3),
            redirect: RedirectPolicy::None,
            protocol_retry: ProtocolRetryPolicy::Default,
            public_only: false,
        };
        assert!(matches!(
            cache.get_or_build(no_proxy_conflict, "GET a"),
            Err(HttpClientError::InvalidRequest { .. })
        ));
    }
}
