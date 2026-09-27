use super::*;
use std::fs;
use std::os::unix::fs::symlink;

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
