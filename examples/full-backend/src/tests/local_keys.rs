use crate::{access, resources};
use kxed::prelude::*;
use kxed::ConfigRepository;

fn loader(environment: &str, bind: &str) -> Result<ConfigLoader, kxed::ConfigError> {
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
        let error = access::reject_local_beyond_loopback(&repository("local", bind)).unwrap_err();
        assert!(
            error.to_string().contains("public demo keys"),
            "{bind}: {error}"
        );
    }
    for bind in ["127.0.0.1:8080", "[::1]:8080"] {
        access::reject_local_beyond_loopback(&repository("local", bind)).unwrap();
    }
    let error = access::runtime(|| loader("local", "0.0.0.0:8080"))
        .err()
        .expect("the application must refuse to build its runtime");
    assert!(error.to_string().contains("public demo keys"), "{error}");
}

/// production 不带演示密钥，公网绑定照常放行，密钥是否注入由各 section 自己校验。
#[test]
fn other_environments_may_bind_beyond_loopback() {
    access::reject_local_beyond_loopback(&repository("production", "0.0.0.0:8080")).unwrap();
}
