use super::config_check_tests::{runtime_with, start_outcome};
use crate::App;
use kxed_core::{AppCtxAccess as _, ConfigError, ConfigRepository};
use serde_json::json;

#[derive(serde::Deserialize)]
struct AppOwned {
    limit: u32,
}

impl kxed_core::ConfigSection for AppOwned {
    const NAMESPACE: &'static str = "app_owned";

    fn defaults() -> serde_json::Value {
        json!({ "limit": 1 })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_range(Self::NAMESPACE, "limit", self.limit.into(), 1, 10)
    }
}

kxed_core::config_section!(AppOwned);

struct Limit(u32);

fn limit_state(config: &ConfigRepository) -> crate::Result<Limit> {
    let limit = config.section::<AppOwned>()?.limit;
    if limit == 7 {
        return Err("limit 7 is reserved".into());
    }
    Ok(Limit(limit))
}

/// 应用自己的 section 没有 owner，不论 main 读没读过、有没有配置值，预检与 start 都按同一 schema 校验。
#[tokio::test]
async fn application_sections_are_always_checked() {
    let expected = "limit must be between 1 and 10";
    let overrides = [("app_owned.limit", json!(11))];
    let report = App::new().config(runtime_with(&overrides)).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let started = start_outcome(App::new().config(runtime_with(&overrides))).await;
    assert!(started.unwrap_err().contains(expected));
}

/// `provide_with` 在预检与 start 各执行一次，错误带调用位置且两边相同；成功时值经 `state` 读到。
#[tokio::test]
async fn provide_with_runs_in_the_check_and_in_start() {
    let reserved = [("app_owned.limit", json!(7))];
    let app = || {
        App::new()
            .config(runtime_with(&reserved))
            .provide_with(limit_state)
    };
    let line = line!() - 2;
    let report = app().check_config();
    let located = format!("App::provide_with at {}:{line}:", file!());
    let named = |error: &String| error.contains(&located) && error.contains("limit 7 is reserved");
    assert!(report.errors.iter().any(named), "{report}");
    let started = start_outcome(app()).await.unwrap_err();
    assert!(named(&started), "{started}");

    let running = App::new()
        .config(runtime_with(&[("app_owned.limit", json!(3))]))
        .provide_with(limit_state)
        .start()
        .await
        .expect("a valid section starts");
    assert_eq!(running.require_state::<Limit>().expect("provided").0, 3);
    running.shutdown().await.expect("app shutdown");
}
