//! `#[derive(ConfigSection)]` 与 `App::provide_with`：缺省值、来源优先级、必填项与 `check` 的错误在预检和 `start`
//! 里是同一条，报错写出改法且不回显取值；`check` 可直接返回 handler 的 `AppErr`。section 归 `DeriveOwner` 所有，同一 binary 里不注册它的 App 不读它。

use kxed::plugin::Plugin;
use kxed::prelude::*;

struct DeriveOwner;

impl Plugin for DeriveOwner {}

#[derive(Deserialize, ConfigSection)]
#[config(namespace = "derive_probe", owners = [DeriveOwner], check = check_probe)]
struct DeriveProbeConfig {
    #[config(default = 8)]
    limit: u32,
    endpoint: String,
}

fn check_probe(config: &DeriveProbeConfig) -> Result<(), AppErr> {
    if config.limit == 0 {
        Err(AppErr::bad_request("limit must be at least 1"))
    } else {
        Ok(())
    }
}

fn app(overrides: &[(&str, &str)]) -> App {
    let mut loader = crate::ephemeral::config();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).expect("override");
    }
    App::new().config(loader).plugin(DeriveOwner)
}

/// 同一份配置先预检再启动：预检必须列出 `start` 报的那一条错误。
async fn rejected_alike(overrides: &[(&str, &str)]) -> String {
    let report = app(overrides).check_config();
    let error = app(overrides)
        .start()
        .await
        .err()
        .expect("the configuration must fail startup")
        .to_string();
    assert!(
        report.errors.contains(&error),
        "{error} missing from {report}"
    );
    error
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_required_field_names_the_key_file_and_variable() {
    let error = rejected_alike(&[("derive_probe.limit", "3")]).await;
    assert!(
        error.contains("`derive_probe.endpoint` is required: set it in config/derive_probe.toml or KXED__DERIVE_PROBE__ENDPOINT"),
        "{error}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_check_function_and_type_errors_fail_without_echoing_the_value() {
    let error = rejected_alike(&[
        ("derive_probe.endpoint", "smtp.internal"),
        ("derive_probe.limit", "0"),
    ])
    .await;
    assert!(error.contains("limit must be at least 1"), "{error}");
    assert!(error.contains("derive_probe"), "{error}");

    let error = rejected_alike(&[
        ("derive_probe.endpoint", "smtp.internal"),
        ("derive_probe.limit", "sentinel-value"),
    ])
    .await;
    assert!(error.contains("derive_probe.limit"), "{error}");
    assert!(!error.contains("sentinel-value"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loader_overrides_beat_loader_defaults_which_beat_declared_defaults() {
    let running = app(&[("derive_probe.endpoint", "smtp.internal")])
        .start()
        .await
        .expect("start");
    let config = running.config::<DeriveProbeConfig>().unwrap();
    assert_eq!(
        (config.limit, config.endpoint.as_str()),
        (8, "smtp.internal")
    );
    running.shutdown().await.expect("shutdown");

    let layered = |with_override: bool| {
        let mut loader = crate::ephemeral::config()
            .with_override("derive_probe.endpoint", "smtp.internal")
            .and_then(|loader| loader.with_default("derive_probe.limit", 5))
            .expect("loader");
        if with_override {
            loader = loader
                .with_override("derive_probe.limit", 6)
                .expect("override");
        }
        App::new().config(loader).plugin(DeriveOwner)
    };
    for (with_override, expected) in [(false, 5), (true, 6)] {
        let running = layered(with_override).start().await.expect("start");
        assert_eq!(
            running.config::<DeriveProbeConfig>().unwrap().limit,
            expected
        );
        running.shutdown().await.expect("shutdown");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_provide_with_failure_is_reported_by_the_check_and_by_start() {
    struct Mailer;

    let failing = || {
        App::new()
            .config(crate::ephemeral::config())
            .provide_with(|_config| -> kxed::Result<Mailer> { Err("mailer misconfigured".into()) })
    };
    let report = failing().check_config();
    let error = failing()
        .start()
        .await
        .err()
        .expect("a failing provide_with must fail startup")
        .to_string();
    assert!(error.contains("mailer misconfigured"), "{error}");
    assert!(error.contains("App::provide_with at"), "{error}");
    assert!(
        report.errors.contains(&error),
        "{error} missing from {report}"
    );

    let running = App::new()
        .config(
            crate::ephemeral::config()
                .with_override("derive_probe.endpoint", "smtp.internal")
                .expect("override"),
        )
        .plugin(DeriveOwner)
        .provide_with(|config| {
            let probe = config.config::<DeriveProbeConfig>()?;
            Ok(format!("{}:{}", probe.endpoint, probe.limit))
        })
        .start()
        .await
        .expect("start");
    assert_eq!(
        *running.require_state::<String>().unwrap(),
        "smtp.internal:8"
    );
    running.shutdown().await.expect("shutdown");
}
