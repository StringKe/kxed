use kxed_core::ConfigLoader;
use kxed_plugin_redis::RedisConfig;

fn rejection(url: &str) -> String {
    let Err(error) = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .load()
        .unwrap()
        .section::<RedisConfig>()
    else {
        panic!("{url} must be rejected");
    };
    error.to_string()
}

#[cfg(not(any(feature = "rustls", feature = "rustls-ring")))]
#[test]
fn tls_schemes_name_the_missing_tls_feature() {
    for url in ["rediss://localhost:6380", "valkeys://localhost:6380"] {
        let message = rejection(url);
        assert!(message.contains("redis-rustls"), "{message}");
        assert!(message.contains("rustls-ring"), "{message}");
    }
}

#[cfg(not(feature = "unix-sockets"))]
#[test]
fn unix_schemes_name_the_missing_unix_sockets_feature() {
    let message = rejection("redis+unix:///tmp/r.sock");
    assert!(message.contains("redis-unix-sockets"), "{message}");
    assert!(!message.contains("/tmp/r.sock"), "{message}");
}

#[test]
fn unknown_schemes_list_the_supported_ones_without_echoing_credentials() {
    let message = rejection("http://alice:secret@x");
    assert!(message.contains("scheme is not supported"), "{message}");
    assert!(!message.contains("secret"), "{message}");
    assert!(!message.contains("alice"), "{message}");
}
