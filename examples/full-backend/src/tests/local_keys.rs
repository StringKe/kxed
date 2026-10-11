use crate::{access, build_app, resources};
use kxed::config::{ConfigError, ConfigRepository};
use kxed::prelude::*;

fn loader(environment: &str, bind: &str) -> Result<ConfigLoader, ConfigError> {
    resources::config_loader()
        .environment(environment)?
        .read_dotenv(false)
        .read_process_environment(false)
        .with_override("server.http.bind", bind)
}

fn repository(environment: &str, bind: &str) -> ConfigRepository {
    loader(environment, bind).unwrap().load().unwrap()
}

/// local overlay 的密钥公开在仓库里：绑到回环之外就能被任何人伪造身份，预检与启动都要拒绝。
#[test]
fn local_demo_keys_refuse_a_non_loopback_bind() {
    for bind in ["0.0.0.0:8080", "[::]:8080", "192.0.2.10:8080"] {
        let error = access::local_keys_on_loopback(&repository("local", bind))
            .expect_err("a non-loopback bind is refused");
        assert!(
            error.to_string().contains("public demo keys"),
            "{bind}: {error}"
        );
    }
    for bind in ["127.0.0.1:8080", "[::1]:8080"] {
        assert!(access::local_keys_on_loopback(&repository("local", bind)).is_ok());
    }
    let report = build_app(loader("local", "0.0.0.0:8080").unwrap())
        .unwrap()
        .check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("public demo keys")),
        "{report}"
    );
}

/// 只把独立的 WebSocket 监听绑到回环之外，同样拒绝：`/ws` 也认这把公开的 JWT 密钥。
#[test]
fn local_demo_keys_refuse_a_non_loopback_websocket_bind() {
    let repository = loader("local", "127.0.0.1:8080")
        .unwrap()
        .with_override("server.websocket.bind", "0.0.0.0:8081")
        .unwrap()
        .load()
        .unwrap();
    let error = access::local_keys_on_loopback(&repository)
        .expect_err("a non-loopback WebSocket bind is refused");
    assert!(error.to_string().contains("public demo keys"), "{error}");
}

/// production 不带演示密钥，公网绑定照常放行，密钥是否注入由各 section 自己校验。
#[test]
fn other_environments_may_bind_beyond_loopback() {
    assert!(access::local_keys_on_loopback(&repository("production", "0.0.0.0:8080")).is_ok());
}
