use kxed::task::storage::{RedisTaskStore, RedisTaskStoreConfig, TaskStore};

fn accepts_complete_contract<T: TaskStore>() {}

fn main() {
    accepts_complete_contract::<RedisTaskStore>();
    accepts_complete_contract::<kxed_task::storage::RedisTaskStore>();
    let config = RedisTaskStoreConfig {
        url: "valkey://127.0.0.1:6379/0".to_owned().into(),
        ..Default::default()
    };
    config.validate().unwrap();
    let _plugin = kxed_task::TaskPlugin::new(Default::default()).with_redis_storage(config);
    let repository = kxed::ConfigLoader::testing()
        .with_override("tasks.storage.url", "redis://127.0.0.1:6379/0")
        .unwrap()
        .load()
        .unwrap();
    kxed::RuntimeConfig::from_repository(repository).unwrap();
}
