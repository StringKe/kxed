use super::systemd::place;
use super::unit::{plain_path, ServiceUnit};
use super::SETUP;
use crate::app::cli::builtin::tests::call;
use crate::App;
use kxed_core::command::ParsedArgs;
use kxed_core::ConfigLoader;
use serde_json::Value;
use std::path::Path;

fn app(environment: &str) -> App {
    let loader = ConfigLoader::new()
        .read_process_environment(false)
        .environment(environment)
        .expect("environment name");
    App::new().config(loader)
}

async fn setup_rows(workdir: &Path, environment: &str) -> Vec<(String, String, String)> {
    let mut args = ParsedArgs::new();
    args.push("workdir", workdir.display().to_string());
    let outcome = call(&SETUP, app(environment), args).await;
    assert_eq!(outcome.code, 0);
    let Value::Array(rows) = outcome.output.to_json() else {
        panic!("setup returns a table");
    };
    rows.iter()
        .map(|row| {
            let cell = |key: &str| row[key].as_str().expect(key).to_owned();
            (cell("item"), cell("path"), cell("state"))
        })
        .collect()
}

/// 第一次建出全部目录与 `.env`；第二次全部报 exists，手改过的 `.env` 原样保留。建好的布局让显式环境通过 `config check` 的环境存在检查。
#[tokio::test]
async fn setup_creates_the_layout_once_and_keeps_existing_files() {
    let root = tempfile::tempdir().expect("tempdir");
    let workdir = root.path().join("srv/app");
    let first = setup_rows(&workdir, "staging").await;
    let expected = [
        ("workdir", workdir.clone()),
        ("config", workdir.join("config")),
        ("environment", workdir.join("config/environments/staging")),
        ("data", workdir.join("data")),
        ("dotenv", workdir.join(".env")),
    ];
    assert_eq!(first.len(), expected.len());
    for ((item, path, state), (want, want_path)) in first.iter().zip(&expected) {
        assert_eq!(
            (item.as_str(), path.as_str(), state.as_str()),
            (*want, want_path.display().to_string().as_str(), "created")
        );
    }
    assert_eq!(
        std::fs::read_to_string(workdir.join(".env")).unwrap(),
        "KXED_ENV=staging\n"
    );
    std::fs::write(
        workdir.join(".env"),
        "KXED_ENV=staging\nKXED__SERVER__HTTP__BIND=127.0.0.1:0\n",
    )
    .unwrap();
    let second = setup_rows(&workdir, "staging").await;
    assert!(
        second.iter().all(|(_, _, state)| state == "exists"),
        "{second:?}"
    );
    assert!(std::fs::read_to_string(workdir.join(".env"))
        .unwrap()
        .contains("KXED__SERVER"));
    let report = ConfigLoader::new()
        .root(&workdir)
        .read_process_environment(false)
        .load();
    let sources = report.expect("the layout loads").sources().clone();
    assert_eq!(sources.environment, "staging");
    assert!(sources.environment_overlay);
}

/// 已有同名普通文件时报错退出，不删除也不改写那个文件。
#[tokio::test]
async fn setup_refuses_a_file_where_a_directory_belongs() {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::write(root.path().join("data"), "keep").unwrap();
    let mut args = ParsedArgs::new();
    args.push("workdir", root.path().display().to_string());
    let error = match (SETUP.run)(app("local"), args).await {
        Ok(_) => panic!("a file named data is not a data directory"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("is not a directory"), "{error}");
    assert_eq!(
        std::fs::read_to_string(root.path().join("data")).unwrap(),
        "keep"
    );
}

fn ec2() -> String {
    ServiceUnit {
        description: "kxed full backend",
        user: Some("kxed"),
        group: Some("kxed"),
        state_directory: Some("kxed"),
        working_directory: "/var/lib/kxed",
        environment_file: Some("/etc/kxed/kxed.env"),
        checks: &[
            "/usr/bin/sha256sum --check /etc/kxed/kxed.sha256",
            "/usr/bin/test -r ${KXED_CONFIG_DIR}/environments/${KXED_ENV}/tasks.toml",
            "/usr/bin/test -r ${KXED_CONFIG_DIR}/environments/${KXED_ENV}/auth.toml",
        ],
        binary: "/opt/kxed/bin/kxed-example-full-backend",
        memory_max: Some("512M"),
        protect_home: "true",
        writable: None,
    }
    .render()
}

/// 仓库里的 EC2 unit 是同一份模板按 EC2 参数渲染的结果；改模板或改文件的任何一边，这里都会失败。
#[test]
fn the_ec2_unit_is_rendered_from_the_setup_template() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/ec2/kxed.service");
    let committed = std::fs::read_to_string(&path).expect("deploy/ec2/kxed.service");
    assert_eq!(ec2(), committed);
}

/// 同内容的 unit 报 exists 以便重跑补完启用；内容不同的 unit 原样保留并报错；成功后不留临时文件。
#[test]
fn placing_a_unit_never_overwrites_a_different_one() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = root.path().join("app.service");
    assert_eq!(place(&path, "one\n").unwrap(), "created");
    assert_eq!(place(&path, "one\n").unwrap(), "exists");
    let error = place(&path, "two\n").expect_err("different content is refused");
    assert!(
        error.to_string().contains("nothing was overwritten"),
        "{error}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\n");
    let names: Vec<_> = std::fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["app.service"]);
}

#[test]
fn unit_paths_with_shell_or_specifier_characters_are_refused() {
    for accepted in ["/srv/app", "/opt/kxed/bin/app-1.2_x+y@z"] {
        assert!(plain_path(accepted), "{accepted}");
    }
    for refused in [
        "",
        "/srv/my app",
        "/srv/100%",
        "/srv/$HOME",
        "/srv/a'b",
        "/srv/a\nb",
        "/srv/中",
    ] {
        assert!(!plain_path(refused), "{refused:?}");
    }
}

#[tokio::test]
async fn setup_keygen_prints_valid_env_line_and_rejects_startup_flag() {
    let mut args = ParsedArgs::new();
    args.set_flag("keygen");
    let outcome = call(&SETUP, app("local"), args).await;
    assert_eq!(outcome.code, 0);
    let Value::String(line) = outcome.output.to_json() else {
        panic!("setup --keygen returns a text line");
    };
    let key = line
        .strip_prefix("KXED__APP__KEY=")
        .expect("KXED__APP__KEY= prefix");
    assert!(
        kxed_core::crypto::AppKey::from_base64(key).is_ok(),
        "{line}"
    );

    let mut conflict = ParsedArgs::new();
    conflict.set_flag("keygen");
    conflict.set_flag("startup");
    let error = (SETUP.run)(app("local"), conflict)
        .await
        .err()
        .expect("--keygen + --startup must fail");
    assert!(error.to_string().contains("--startup"), "{error}");
}
