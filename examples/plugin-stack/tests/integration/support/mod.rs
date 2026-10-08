pub mod http_client;

use kxed::prelude::*;
use kxed::ConfigRepository;

pub fn repository(environment: &str, ephemeral: bool) -> ConfigRepository {
    let loader = loader(environment);
    if !ephemeral {
        return loader.load().unwrap();
    }
    ephemeral_binds(loader).load().unwrap()
}

/// 模拟部署在自定义环境里注入独立的 session 与 JWT secret。
pub fn injected_secrets_repository(environment: &str) -> ConfigRepository {
    ephemeral_binds(loader(environment))
        .with_override("session.cookie.protection.key_base64", "c3RhZ2luZy1pbmplY3RlZC1zZXNzaW9uLXNpZ25pbmcta2V5LTAxMjM0NTY3ODlhYmNkZWYwMTIzNDU2Nzg5YWI=")
        .unwrap()
        .with_override(
            "auth.jwt.keys",
            kxed::serde_json::json!([{
                "kid": "injected",
                "algorithm": "HS256",
                "material": { "format": "hmac_base64", "value": "c3RhZ2luZy1pbmplY3RlZC1qd3QtaG1hYy1rZXktMDEyMzQ1Njc4OWFiY2RlZg==" }
            }]),
        )
        .unwrap()
        .load()
        .unwrap()
}

pub fn loader(environment: &str) -> ConfigLoader {
    ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment(environment)
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false)
}

pub fn ephemeral_binds(loader: ConfigLoader) -> ConfigLoader {
    loader
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.tcp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
}
