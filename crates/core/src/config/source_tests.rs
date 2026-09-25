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
