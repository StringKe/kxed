use crate::redis::config::section_error;
use crate::redis::tls;
use kxed_core::ConfigError;

const MAX_URL_BYTES: usize = 8_192;

/// 错误只回显 scheme：URL 其余部分可能带密码或内网节点地址。空串表示未配置 Redis，由 plugin 跳过连接。
pub(crate) fn validate(value: &str) -> Result<(), ConfigError> {
    if value.is_empty() {
        return Ok(());
    }
    if value.len() > MAX_URL_BYTES
        || value.trim() != value
        || value.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return Err(section_error(
            "redis URL must be at most 8192 bytes, without surrounding whitespace or control characters",
        ));
    }
    let scheme = value.split_once("://").map(|(scheme, _)| scheme);
    let Some(scheme) = scheme.filter(|scheme| known_scheme(scheme)) else {
        return Err(section_error(
            "redis URL scheme is not supported; use redis, rediss, valkey, valkeys, their -cluster or -sentinel variants, or redis+unix and valkey+unix",
        ));
    };
    let tls = scheme.starts_with("rediss") || scheme.starts_with("valkeys");
    if tls && !cfg!(any(feature = "redis-tls", feature = "redis-tls-ring")) {
        return Err(section_error(format!(
            "redis URL scheme `{scheme}` needs TLS: enable the kxed feature `redis-tls` or `redis-tls-ring` (kxed-plugins feature `redis-tls` or `redis-tls-ring`)"
        )));
    }
    if scheme.ends_with("+unix") && !cfg!(feature = "redis-unix-sockets") {
        return Err(section_error(format!(
            "redis URL scheme `{scheme}` needs the kxed feature `redis-unix-sockets` (kxed-plugins feature `redis-unix-sockets`)"
        )));
    }
    // Fred 不开 sentinel-auth 时照样连 sentinel，只是丢掉这两个参数改用 URL 的 userinfo，不报错。
    if scheme.ends_with("-sentinel")
        && !cfg!(feature = "redis-sentinel")
        && has_sentinel_credentials(value)
    {
        return Err(section_error(
            "redis URL parameters sentinelUsername and sentinelPassword need the kxed feature `redis-sentinel` (kxed-plugins feature `redis-sentinel`)",
        ));
    }
    if scheme.ends_with("-cluster") && has_nonzero_cluster_db(value) {
        return Err(section_error(
            "redis cluster URLs do not support selecting a non-zero database",
        ));
    }
    tls::parse(value)
        .map(|_| ())
        .map_err(|_| section_error("redis URL could not be parsed"))
}

fn has_sentinel_credentials(url: &str) -> bool {
    kxed_utils::url::UrlBuilder::parse(url).is_ok_and(|parsed| {
        parsed.query_param("sentinelUsername").is_some()
            || parsed.query_param("sentinelPassword").is_some()
    })
}

fn has_nonzero_cluster_db(url: &str) -> bool {
    let Some((_, after_scheme)) = url.split_once("://") else {
        return false;
    };
    let without_query = after_scheme.split(['?', '#']).next().unwrap_or("");
    let Some((_, path)) = without_query.split_once('/') else {
        return false;
    };
    let trimmed = path.trim_matches('/');
    !trimmed.is_empty() && trimmed != "0"
}

fn known_scheme(scheme: &str) -> bool {
    matches!(
        scheme,
        "redis"
            | "rediss"
            | "valkey"
            | "valkeys"
            | "redis-cluster"
            | "rediss-cluster"
            | "valkey-cluster"
            | "valkeys-cluster"
            | "redis-sentinel"
            | "rediss-sentinel"
            | "valkey-sentinel"
            | "valkeys-sentinel"
            | "redis+unix"
            | "valkey+unix"
    )
}
