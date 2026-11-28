use kxed_core::ConfigLoader;
use kxed_plugins::redis::RedisConfig;

fn rejection(url: &str) -> String {
    let Err(error) = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .load()
        .unwrap()
        .config::<RedisConfig>()
    else {
        panic!("{url} must be rejected");
    };
    error.to_string()
}

#[cfg(not(any(feature = "redis-tls", feature = "redis-tls-ring")))]
#[test]
fn tls_schemes_name_the_missing_tls_feature() {
    for url in ["rediss://localhost:6380", "valkeys://localhost:6380"] {
        let message = rejection(url);
        assert!(message.contains("redis-tls"), "{message}");
        assert!(message.contains("redis-tls-ring"), "{message}");
    }
}

#[cfg(not(feature = "redis-unix-sockets"))]
#[test]
fn unix_schemes_name_the_missing_unix_sockets_feature() {
    let message = rejection("redis+unix:///tmp/r.sock");
    assert!(message.contains("redis-unix-sockets"), "{message}");
    assert!(!message.contains("/tmp/r.sock"), "{message}");
}

#[cfg(not(feature = "redis-sentinel"))]
#[test]
fn sentinel_credentials_name_the_missing_sentinel_feature() {
    let message = rejection(
        "redis-sentinel://:secret@localhost:26379?sentinelServiceName=kxed&sentinelPassword=hidden",
    );
    assert!(message.contains("redis-sentinel"), "{message}");
    assert!(
        !message.contains("hidden") && !message.contains("secret"),
        "{message}"
    );
}

#[cfg(not(feature = "redis-sentinel"))]
#[test]
fn sentinel_urls_without_separate_credentials_need_no_feature() {
    let settings = ConfigLoader::testing()
        .with_override(
            "redis.url",
            "redis-sentinel://:secret@localhost:26379?sentinelServiceName=kxed",
        )
        .unwrap()
        .load()
        .unwrap()
        .config::<RedisConfig>();
    assert!(settings.is_ok());
}

#[test]
fn unknown_schemes_list_the_supported_ones_without_echoing_credentials() {
    let message = rejection("http://alice:secret@x");
    assert!(message.contains("scheme is not supported"), "{message}");
    assert!(!message.contains("secret"), "{message}");
    assert!(!message.contains("alice"), "{message}");
}
