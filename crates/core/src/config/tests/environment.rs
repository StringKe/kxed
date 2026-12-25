use super::super::*;
use std::fs;
use std::path::Path;

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// 不读进程环境，测试结果不受运行者 shell 里的 `KXED_ENV` 影响。
fn loader(root: &Path) -> ConfigLoader {
    ConfigLoader::new()
        .root(root)
        .read_process_environment(false)
}

#[test]
fn a_misspelled_environment_fails_instead_of_dropping_its_overlay() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "config/server.toml", "port = 1\n");
    write(
        root.path(),
        "config/environments/production/server.toml",
        "port = 2\n",
    );

    let error = loader(root.path())
        .environment("prodution")
        .unwrap()
        .load()
        .unwrap_err();

    let ConfigError::MissingEnvironment { environment, path } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(environment, "prodution");
    assert_eq!(path, &root.path().join("config/environments/prodution"));
    assert!(
        error.to_string().contains("\"prodution\" selected"),
        "{error}"
    );
}

#[test]
fn an_environment_dotenv_file_alone_satisfies_the_selection() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "config/server.toml", "port = 1\n");
    write(root.path(), ".env.staging", "KXED__SERVER__PORT=3\n");

    let repository = loader(root.path())
        .environment("staging")
        .unwrap()
        .load()
        .unwrap();

    assert_eq!(repository.get::<u16>("server.port").unwrap(), 3);
}

#[test]
fn defaults_and_absent_config_directories_need_no_environment_overlay() {
    let root = tempfile::tempdir().unwrap();
    let repository = loader(root.path())
        .environment("x")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(repository.environment(), "x");
    assert_eq!(repository.sources().config_dir, None);

    write(root.path(), "config/server.toml", "port = 1\n");
    let repository = loader(root.path()).load().unwrap();
    assert_eq!(repository.environment(), "local");
    assert_eq!(
        repository.sources().environment_source,
        EnvironmentOrigin::Default
    );

    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();
    assert_eq!(repository.environment(), "test");
}

#[test]
fn the_root_dotenv_selects_the_environment_and_reports_its_sources() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "config/server.toml",
        "port = 1\nhost = \"base\"\n",
    );
    write(root.path(), "config/plugins/mail.toml", "port = 25\n");
    write(
        root.path(),
        "config/environments/staging/server.toml",
        "port = 2\n",
    );
    write(
        root.path(),
        ".env",
        "KXED_ENV=staging\nRUST_LOG=debug\nDATABASE_URL=postgres://user:hunter2@db/app\n",
    );
    write(
        root.path(),
        ".env.staging",
        "KXED__SERVER__HOST=staging\nRUST_LOG=trace\n",
    );

    let repository = loader(root.path()).load().unwrap();

    assert_eq!(repository.get::<u16>("server.port").unwrap(), 2);
    assert_eq!(repository.get::<String>("server.host").unwrap(), "staging");
    let sources = repository.sources();
    assert_eq!(sources.environment, "staging");
    assert_eq!(sources.environment_source, EnvironmentOrigin::Dotenv);
    let config = root.path().join("config");
    assert_eq!(sources.config_dir.as_deref(), Some(config.as_path()));
    assert_eq!(
        sources.files,
        [
            config.join("server.toml"),
            config.join("plugins/mail.toml"),
            config.join("environments/staging/server.toml"),
        ]
    );
    assert_eq!(
        sources.dotenv,
        [root.path().join(".env"), root.path().join(".env.staging")]
    );
    assert_eq!(sources.dotenv_ignored, ["RUST_LOG", "DATABASE_URL"]);
    assert!(!format!("{sources:?}").contains("hunter2"));
}

#[test]
fn only_an_overlay_loaded_for_the_default_environment_is_implicit() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "config/server.toml", "port = 1\n");
    let bare = loader(root.path()).load().unwrap();
    assert!(!bare.sources().has_implicit_environment_overlay());

    write(root.path(), ".env.local", "KXED__SERVER__PORT=2\n");
    let dotenv = loader(root.path()).load().unwrap();
    assert!(dotenv.sources().has_implicit_environment_overlay());

    write(
        root.path(),
        "config/environments/local/server.toml",
        "port = 3\n",
    );
    let implicit = loader(root.path()).load().unwrap();
    assert!(implicit.sources().environment_overlay);
    assert!(implicit.sources().has_implicit_environment_overlay());
    let selected = loader(root.path()).environment("local").unwrap().load();
    assert!(
        !selected
            .unwrap()
            .sources()
            .has_implicit_environment_overlay()
    );
}

#[test]
fn the_root_dotenv_selects_the_config_directory() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "mounted/server.toml", "port = 7\n");
    write(root.path(), ".env", "KXED_CONFIG_DIR=mounted\n");

    let repository = loader(root.path()).load().unwrap();

    assert_eq!(repository.get::<u16>("server.port").unwrap(), 7);
    assert!(repository.sources().dotenv_ignored.is_empty());
}

#[test]
fn an_environment_dotenv_cannot_reselect_the_environment() {
    for name in ["KXED_ENV", "KXED_CONFIG_DIR"] {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), ".env.staging", &format!("{name}=production\n"));

        let error = loader(root.path())
            .environment("staging")
            .unwrap()
            .load()
            .unwrap_err();

        assert!(
            matches!(&error, ConfigError::EnvironmentSelector { name: rejected, .. } if *rejected == name),
            "{error:?}"
        );
    }
}

#[test]
fn the_builder_and_the_process_environment_outrank_the_dotenv_selector() {
    const CHILD_ROOT: &str = "KXED_TEST_CORE_CHILD_ENVIRONMENT_SELECTOR_ROOT";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let root = Path::new(&root);
        let process = ConfigLoader::new().root(root).load().unwrap();
        assert_eq!(process.environment(), "production");
        assert_eq!(
            process.sources().environment_source,
            EnvironmentOrigin::Process
        );
        let builder = ConfigLoader::new()
            .root(root)
            .environment("staging")
            .unwrap()
            .load()
            .unwrap();
        assert_eq!(
            builder.sources().environment_source,
            EnvironmentOrigin::Builder
        );
        assert_eq!(builder.get::<u16>("server.port").unwrap(), 2);
        return;
    }
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "config/environments/staging/server.toml",
        "port = 2\n",
    );
    write(
        root.path(),
        "config/environments/production/server.toml",
        "port = 3\n",
    );
    write(root.path(), ".env", "KXED_ENV=staging\n");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("the_builder_and_the_process_environment_outrank_the_dotenv_selector")
        .arg("--nocapture")
        .env(CHILD_ROOT, root.path())
        .env("KXED_ENV", "production")
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn explicit_env_file_loads_config_and_fails_closed_when_missing() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "config/server.toml", "port = 3000\n");
    write(
        root.path(),
        "config/environments/production/server.toml",
        "port = 8080\n",
    );
    write(
        root.path(),
        "shared/app.env",
        "KXED_ENV=production\nKXED__SERVER__PORT=9090\n",
    );

    let repo = ConfigLoader::new()
        .root(root.path())
        .read_process_environment(false)
        .env_file("shared/app.env")
        .load()
        .unwrap();
    assert_eq!(repo.environment(), "production");
    assert_eq!(repo.get::<u16>("server.port").unwrap(), 9090);

    let missing = ConfigLoader::new()
        .root(root.path())
        .read_process_environment(false)
        .env_file("shared/missing.env")
        .load();
    assert!(matches!(missing, Err(ConfigError::Read { .. })));
}
