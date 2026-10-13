use crate::{SessionConfig, SessionPlugin};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;

const MAX_RECORD_BYTES: u64 = 1_048_576;
const MAX_MEMORY_CAPACITY: u64 = 1_000_000;
const MEMORY_PAYLOAD_BUDGET: u64 = 256 * 1024 * 1024;

fn section(overrides: &[(&str, u64)]) -> Result<(), String> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    loader
        .load()
        .unwrap()
        .config::<SessionConfig>()
        .map(drop)
        .map_err(|error| error.to_string())
}

#[test]
fn record_and_pool_sizes_accept_their_bounds_and_reject_one_beyond() {
    for (path, low, high) in [
        ("session.max_record_bytes", 256, MAX_RECORD_BYTES),
        ("session.memory.max_capacity", 1, MAX_MEMORY_CAPACITY),
        (
            "session.memory.anonymous_max_capacity",
            1,
            MAX_MEMORY_CAPACITY,
        ),
    ] {
        assert!(section(&[(path, low)]).is_ok(), "{path} = {low}");
        assert!(section(&[(path, high)]).is_ok(), "{path} = {high}");
        let field = path.trim_start_matches("session.");
        for invalid in [low - 1, high + 1] {
            let error = section(&[(path, invalid)]).expect_err("out of bounds must fail");
            assert!(error.contains(field), "{error}");
        }
    }
}

/// 两个池按最大记录计的驻留字节恰好等于 256MiB 时可以启动；任一池多一条就在启动时拒绝。
#[tokio::test]
async fn a_memory_store_sized_exactly_to_the_payload_budget_boots() {
    let pool = MEMORY_PAYLOAD_BUDGET / MAX_RECORD_BYTES / 2;
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", MAX_RECORD_BYTES)
        .config_override("session.memory.max_capacity", pool)
        .config_override("session.memory.anonymous_max_capacity", pool)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .expect("a store at exactly the payload budget boots");
    running.shutdown().await.unwrap();

    let error = PluginHarness::new()
        .config_override("session.max_record_bytes", MAX_RECORD_BYTES)
        .config_override("session.memory.max_capacity", pool)
        .config_override("session.memory.anonymous_max_capacity", pool + 1)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("one record over the payload budget must fail")
        .to_string();
    assert!(error.contains("256 MiB payload budget"), "{error}");
}

/// `plugins_with` 只有类型声明时预检只跑 `check_type_config`：超出预算的内存后端在这里、实例预检与启动给出同一条错误。
#[tokio::test]
async fn an_over_budget_memory_store_fails_the_same_in_the_type_check_and_start() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let pool = MEMORY_PAYLOAD_BUDGET / MAX_RECORD_BYTES / 2;
    let overrides = [
        ("session.max_record_bytes", MAX_RECORD_BYTES),
        ("session.memory.max_capacity", pool),
        ("session.memory.anonymous_max_capacity", pool + 1),
    ];
    let mut loader = ConfigLoader::testing();
    let mut harness = PluginHarness::new();
    for (path, value) in overrides {
        loader = loader.with_override(path, value).unwrap();
        harness = harness.config_override(path, value);
    }
    let probe = ProcessLocalProbe::new(loader.load().unwrap(), Vec::new());
    let checked = <SessionPlugin as Plugin>::check_type_config(&probe)
        .expect_err("the type-declared check must fail")
        .to_string();
    assert!(checked.contains("256 MiB payload budget"), "{checked}");
    let instance = SessionPlugin::new()
        .check_config(&probe)
        .expect_err("the instance check must fail");
    assert_eq!(instance.to_string(), checked);
    let error = harness
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("one record over the payload budget must fail");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}\n{checked}");
}
