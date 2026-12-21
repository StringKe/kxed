use super::TaskStoreError;
use std::time::Duration;

pub(super) const NAMESPACE_RULE: &str = "namespace must be 1..=128 ASCII letters, digits or ._-";
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
pub(super) const URL_SYNTAX_RULE: &str = "url is not a parseable connection URL";

/// SQL 与 Redis 连接配置共用的字段规则；错误只写字段与要求，不回显配置值。
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
pub(super) fn validate(
    url: &str,
    namespace: &str,
    max_connections: u32,
    startup_timeout: Duration,
    connect_timeout: Duration,
) -> Result<(), TaskStoreError> {
    if url.is_empty()
        || url.len() > 8192
        || url.trim() != url
        || url.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return Err(TaskStoreError::InvalidConfig(
            "url must be 1..=8192 bytes without surrounding whitespace or control characters",
        ));
    }
    validate_connection_fields(namespace, max_connections, startup_timeout, connect_timeout)
}

/// 不含 URL 的字段规则：没有编入任何存储后端的应用也按同一组边界拒绝错配置。
pub fn validate_connection_fields(
    namespace: &str,
    max_connections: u32,
    startup_timeout: Duration,
    connect_timeout: Duration,
) -> Result<(), TaskStoreError> {
    if !valid_namespace(namespace) {
        return Err(TaskStoreError::InvalidConfig(NAMESPACE_RULE));
    }
    if !(1..=256).contains(&max_connections) {
        return Err(TaskStoreError::InvalidConfig(
            "max_connections must be in 1..=256",
        ));
    }
    for (duration, rule) in [
        (
            startup_timeout,
            "startup_timeout must be greater than 0 and at most 300s",
        ),
        (
            connect_timeout,
            "connect_timeout must be greater than 0 and at most 300s",
        ),
    ] {
        if duration.is_zero() || duration > Duration::from_secs(300) {
            return Err(TaskStoreError::InvalidConfig(rule));
        }
    }
    Ok(())
}

pub(super) fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.len() <= 128
        && namespace
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::valid_namespace;

    #[test]
    fn valid_namespace_allows_ascii_alphanumeric_and_separators_only() {
        for ok in ["kxed", "a", "prod_app-1.v2", &"a".repeat(128)] {
            assert!(valid_namespace(ok), "expected valid namespace: {ok}");
        }
    }

    #[test]
    fn valid_namespace_rejects_hash_tag_metacharacters_and_bounds() {
        let too_long = "a".repeat(129);
        for bad in [
            "",
            &too_long,
            "{ns}",
            "a{b",
            "a}b",
            "a%20b",
            "a:b",
            "space name",
            "line\nbreak",
            "中文",
        ] {
            assert!(!valid_namespace(bad), "expected invalid namespace: {bad:?}");
        }
    }
}
