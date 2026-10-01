use super::*;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

#[test]
fn projected_volume_layout_reads_each_key_once_through_its_symlink() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    let payload = config.join("..2026_09_25_00_00_00.000000001");
    fs::create_dir_all(payload.join("plugins")).unwrap();
    fs::write(payload.join("server.toml"), "port = 4800\n").unwrap();
    fs::write(payload.join("plugins/cache.toml"), "capacity = 64\n").unwrap();
    symlink("..2026_09_25_00_00_00.000000001", config.join("..data")).unwrap();
    symlink("..data/server.toml", config.join("server.toml")).unwrap();
    symlink("..data/plugins", config.join("plugins")).unwrap();

    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();

    assert_eq!(repository.get::<u16>("server.port").unwrap(), 4800);
    assert_eq!(
        repository.get::<usize>("plugins.cache.capacity").unwrap(),
        64
    );
    assert_eq!(repository.unclaimed_namespaces(), ["plugins", "server"]);
}

#[test]
fn a_nested_namespace_file_overrides_the_same_table_in_its_parent_file() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    fs::create_dir_all(config.join("plugins")).unwrap();
    fs::write(
        config.join("plugins.toml"),
        "[mail]\nport = 1\nhost = \"parent\"\n",
    )
    .unwrap();
    fs::write(config.join("plugins/mail.toml"), "port = 2\n").unwrap();

    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();

    assert_eq!(repository.get::<u16>("plugins.mail.port").unwrap(), 2);
    assert_eq!(
        repository.get::<String>("plugins.mail.host").unwrap(),
        "parent"
    );
}

#[test]
fn hidden_entries_are_not_configuration() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    fs::create_dir_all(config.join(".git")).unwrap();
    fs::write(config.join(".git/config.toml"), "port = 1\n").unwrap();
    fs::write(config.join(".server.toml"), "port = 2\n").unwrap();
    fs::write(config.join("server.toml"), "port = 4900\n").unwrap();

    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();

    assert_eq!(repository.get::<u16>("server.port").unwrap(), 4900);
    assert_eq!(repository.unclaimed_namespaces(), ["server"]);
}

#[test]
fn a_directory_symlink_loop_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    fs::create_dir_all(config.join("plugins")).unwrap();
    symlink("..", config.join("plugins/parent")).unwrap();

    let error = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap_err();

    assert!(matches!(error, ConfigError::Read { .. }), "{error:?}");
}

#[test]
fn a_dangling_symlink_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    fs::create_dir_all(&config).unwrap();
    symlink("missing/server.toml", config.join("server.toml")).unwrap();

    let error = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap_err();

    assert!(matches!(error, ConfigError::Read { .. }), "{error:?}");
}

#[test]
fn a_toml_syntax_error_reports_its_line_without_echoing_the_file() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("server.toml"),
        "port = 4800\ntoken = \"hunter2\" trailing\n",
    )
    .unwrap();

    let error = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap_err();

    let message = error.to_string();
    assert!(matches!(error, ConfigError::ConfigFile { .. }), "{error:?}");
    assert!(message.contains("at line 2, column "), "{message}");
    assert!(!message.contains("hunter2"), "{message}");
}

/// 以 0o000 运行 `load`，恢复权限后再返回结果；权限不生效（root）时返回 None。
fn denied<T>(path: &Path, load: impl FnOnce() -> T) -> Option<T> {
    let metadata = fs::metadata(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    let enforced = if metadata.is_dir() {
        fs::read_dir(path).is_err()
    } else {
        fs::read(path).is_err()
    };
    let result = enforced.then(load);
    fs::set_permissions(path, metadata.permissions()).unwrap();
    result
}

fn permission_denied(error: &ConfigError) -> bool {
    matches!(error, ConfigError::Read { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied)
}

#[test]
fn unreadable_config_and_dotenv_files_report_their_io_error() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    fs::create_dir_all(&config).unwrap();
    let file = config.join("server.toml");
    fs::write(&file, "port = 4800\n").unwrap();
    let dotenv = root.path().join(".env");
    fs::write(&dotenv, "KXED__SERVER__PORT=4900\n").unwrap();
    let loader = || ConfigLoader::testing().root(root.path());

    let Some(files) = denied(&file, || loader().read_files(true).load()) else {
        return;
    };
    let error = files.unwrap_err();
    assert!(permission_denied(&error), "{error:?}");
    let error = denied(&dotenv, || loader().read_dotenv(true).load())
        .unwrap()
        .unwrap_err();
    assert!(permission_denied(&error), "{error:?}");
}

/// 默认 `config` 与 `.env` 允许缺席，但 stat 失败不是缺席：跳过会让进程带默认值启动。
#[test]
fn unstatable_default_config_directory_and_dotenv_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    let app = root.path().join("app");
    fs::create_dir_all(app.join("config")).unwrap();
    fs::write(app.join(".env"), "KXED__SERVER__PORT=4900\n").unwrap();
    let loader = || ConfigLoader::testing().root(app.as_path());

    let Some((files, dotenv)) = denied(&app, || {
        (
            loader().read_files(true).load(),
            loader().read_dotenv(true).load(),
        )
    }) else {
        return;
    };
    for error in [files.unwrap_err(), dotenv.unwrap_err()] {
        assert!(permission_denied(&error), "{error:?}");
    }
}

#[test]
fn a_selected_config_directory_must_exist_while_the_default_may_be_absent() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("confg"), "").unwrap();
    for selected in ["missing", "confg"] {
        let error = ConfigLoader::testing()
            .root(root.path())
            .read_files(true)
            .config_dir(selected)
            .load()
            .unwrap_err();
        assert!(
            matches!(error, ConfigError::MissingConfigDir { .. }),
            "{error:?}"
        );
    }

    let loader = || ConfigLoader::testing().root(root.path());
    assert!(loader().read_files(true).load().is_ok());
    assert!(loader().config_dir("missing").load().is_ok());
}

#[test]
fn a_missing_process_config_directory_fails_closed() {
    const CHILD_ROOT: &str = "KXED_CORE_MISSING_CONFIG_DIR_CHILD_ROOT";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let error = ConfigLoader::new()
            .root(root)
            .read_dotenv(false)
            .load()
            .unwrap_err();
        assert!(
            matches!(error, ConfigError::MissingConfigDir { .. }),
            "{error:?}"
        );
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("a_missing_process_config_directory_fails_closed")
        .arg("--nocapture")
        .env(CHILD_ROOT, root.path())
        .env("KXED_CONFIG_DIR", "mounted-secrets")
        .status()
        .unwrap();
    assert!(status.success());
}
