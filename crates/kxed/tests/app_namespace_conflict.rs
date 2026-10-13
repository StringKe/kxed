//! 应用自己的 `AppConfig` 没写 namespace 时按名字推导出框架已认领的 `app`：预检与 `start` 给出同一个失败结论。
//! 登记表属于整个 binary，冲突的 section 会让同 binary 的其他用例全部失败，所以这个用例自成一个测试二进制。

use kxed::prelude::*;

#[derive(serde::Deserialize, ConfigSection)]
struct AppConfig {
    #[serde(default)]
    _name: String,
}

fn config() -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .expect("override")
}

fn assert_conflict(text: &str) {
    assert!(
        text.contains("config namespace app is declared by both")
            && text.contains("app_namespace_conflict::AppConfig")
            && text.contains("#[config(namespace"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_application_app_config_fails_the_preflight_and_start_alike() {
    let report = App::new().config(config()).check_config();
    assert!(!report.is_ok(), "{report}");
    assert_conflict(&report.to_string());

    let error = App::new()
        .config(config())
        .start()
        .await
        .err()
        .expect("start must reject the namespace conflict");
    assert_conflict(&error.to_string());
}
