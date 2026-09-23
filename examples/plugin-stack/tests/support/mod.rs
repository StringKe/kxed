use kxed::prelude::*;

pub fn repository(environment: &str, ephemeral: bool) -> ConfigRepository {
    let loader = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment(environment)
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false);
    if !ephemeral {
        return loader.load().unwrap();
    }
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
        .load()
        .unwrap()
}
