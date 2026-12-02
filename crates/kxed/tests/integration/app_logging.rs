//! `run` 系列入口安装进程日志：默认设置沿用已有的全局 subscriber，显式设置遇到已有 subscriber 时启动失败。
//! 全局 subscriber 每个进程只能装一次，所以每种情形在独立子进程里运行。

use kxed::logging::Logging;
use kxed::prelude::*;

const CHILD: &str = "KXED_TEST_APP_CHILD_LOGGING";

fn app() -> App {
    App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
}

async fn child(mode: &str) {
    let _existing = Logging::new().init().expect("first subscriber");
    match mode {
        "default" => {
            let supervised = app()
                .supervise()
                .await
                .expect("default logging keeps the installed subscriber");
            supervised
                .expect("started")
                .shutdown()
                .await
                .expect("shutdown");
        }
        "explicit" => {
            let error = match app().logging(Logging::new()).supervise().await {
                Ok(_) => {
                    panic!("an explicit logging setup must not replace an installed subscriber")
                }
                Err(error) => error,
            };
            assert!(error.to_string().contains("already installed"), "{error}");
            assert_eq!(
                kxed::__private::exit_code(Err(error)),
                std::process::ExitCode::FAILURE
            );
        }
        "disabled" => {
            let supervised = app()
                .without_logging()
                .supervise()
                .await
                .expect("start without logging");
            supervised
                .expect("started")
                .shutdown()
                .await
                .expect("shutdown");
        }
        other => panic!("unknown mode {other}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn entry_points_install_logging_without_replacing_an_existing_subscriber() {
    if let Ok(mode) = std::env::var(CHILD) {
        child(&mode).await;
        return;
    }
    for mode in ["default", "explicit", "disabled"] {
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", "app_logging::entry_points_install_logging_without_replacing_an_existing_subscriber", "--nocapture"])
            .env(CHILD, mode)
            .output()
            .expect("spawn logging child");
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("1 passed"), "{mode}: {stdout}");
    }
}

#[tokio::test]
async fn invalid_logging_configuration_exits_with_config_error() {
    if std::env::var_os(CHILD).is_some() {
        let result = app().supervise().await.map(drop);
        assert_eq!(
            kxed::__private::exit_code(result),
            std::process::ExitCode::from(78)
        );
        return;
    }

    for (variable, value, diagnostic) in [
        (
            "KXED_LOG_FORMAT",
            "xml",
            "KXED_LOG_FORMAT \"xml\" is invalid",
        ),
        ("RUST_LOG", "kxed=[invalid", "log filter is invalid"),
    ] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "app_logging::invalid_logging_configuration_exits_with_config_error",
                "--nocapture",
            ])
            .env(CHILD, variable)
            .env_remove("KXED_LOG_FORMAT")
            .env_remove("RUST_LOG")
            .env(variable, value)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{variable}: {stderr}");
        assert!(stderr.contains(diagnostic), "{variable}: {stderr}");
    }
}
