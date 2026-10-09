pub mod http_client;

use kxed::config::ConfigRepository;
use kxed::prelude::*;

pub fn repository(environment: &str) -> ConfigRepository {
    loader(environment).load().unwrap()
}

/// 进程可以真正启动的 loader：监听全部改到回环临时端口，Task 存储换成内存 SQLite。
pub fn ephemeral(environment: &str) -> ConfigLoader {
    ephemeral_binds(loader(environment))
}

/// 模拟部署在自定义环境里注入独立的 session key 与 JWT secret。
pub fn injected_secrets(environment: &str) -> ConfigLoader {
    ephemeral(environment)
        .with_override("session.cookie.protection.key_base64", "c3RhZ2luZy1pbmplY3RlZC1zZXNzaW9uLXNpZ25pbmcta2V5LTAxMjM0NTY3ODlhYmNkZWYwMTIzNDU2Nzg5YWI=")
        .unwrap()
        .with_override("auth.jwt.secret", "c3RhZ2luZy1pbmplY3RlZC1qd3QtaG1hYy1rZXktMDEyMzQ1Njc4OWFiY2RlZg==")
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

fn ephemeral_binds(loader: ConfigLoader) -> ConfigLoader {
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
