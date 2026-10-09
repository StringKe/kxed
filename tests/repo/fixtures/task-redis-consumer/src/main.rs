use kxed::config::ConfigLoader;
use kxed::task::storage::{RedisTaskStore, RedisTaskStoreConfig, TaskStore};
use kxed::App;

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
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "redis://127.0.0.1:6379/0")
        .unwrap();
    let report = App::new().config(loader).check_config();
    assert!(report.is_ok(), "{report}");
}
