use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::object_store::{ObjectStoreMirrorPolicy, ObjectStorePlugin};
use serde_json::Value;

fn mirror_overrides(extra: &[(&str, Value)]) -> Vec<(String, Value)> {
    let mut overrides = vec![
        ("object_store.disks.a.prefix".to_owned(), Value::from("p")),
        ("object_store.disks.b.prefix".to_owned(), Value::from("p")),
    ];
    overrides.extend(
        extra
            .iter()
            .map(|(key, value)| (format!("object_store.disks.{key}"), value.clone())),
    );
    overrides
}

/// 预检与 start 对同一份错误的镜像配置给出同一条配置错误。
#[tokio::test]
async fn invalid_mirror_settings_fail_the_check_and_the_start_alike() {
    let cases: Vec<(Vec<(&str, Value)>, &str)> = vec![
        (vec![("a.mirror_to", "ghost".into())], "does not configure"),
        (vec![("a.mirror_to", "a".into())], "cannot mirror to itself"),
        (
            vec![("a.mirror_policy", "warn".into())],
            "needs disks.a.mirror_to",
        ),
        (
            vec![("a.mirror_to", "b".into()), ("a.read_only", true.into())],
            "remove read_only",
        ),
        (
            vec![("a.mirror_to", "b".into()), ("b.read_only", true.into())],
            "the target is read_only",
        ),
        (
            vec![("a.mirror_to", "b".into()), ("b.mirror_to", "a".into())],
            "cannot chain",
        ),
        (
            vec![
                ("a.mirror_to", "b".into()),
                ("a.mirror_policy", "bogus".into()),
            ],
            "`fail` or `warn`",
        ),
    ];
    for (extra, expected) in cases {
        let overrides = mirror_overrides(&extra);
        let mut loader = ConfigLoader::testing();
        for (path, value) in &overrides {
            loader = loader.with_override(path, value.clone()).unwrap();
        }
        let probe = ProcessLocalProbe::new(loader.load().unwrap(), Vec::new());
        let checked = ObjectStorePlugin::memory()
            .check_config(&probe)
            .expect_err("the config check rejects it")
            .to_string();
        assert!(checked.contains(expected), "{expected}: {checked}");
        let mut harness = PluginHarness::new();
        for (path, value) in &overrides {
            harness = harness.config_override(path, value.clone());
        }
        let error = harness
            .plugin(ObjectStorePlugin::memory())
            .boot()
            .await
            .err()
            .expect("start rejects it");
        assert!(error.to_string().contains(expected), "{expected}: {error}");
        assert!(error.is_configuration(), "{error}");
    }
    assert_eq!(
        ObjectStoreMirrorPolicy::default(),
        ObjectStoreMirrorPolicy::Fail
    );
}
