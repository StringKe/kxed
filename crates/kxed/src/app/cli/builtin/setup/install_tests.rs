use super::install::{default_paths, install_binary, prev_path, stage_install_files};
use crate::App;
use kxed_core::command::Table;
use kxed_core::ConfigLoader;

fn test_app(environment: &str) -> App {
    let loader = ConfigLoader::new()
        .read_process_environment(false)
        .environment(environment)
        .expect("environment name");
    App::new().config(loader)
}

#[test]
fn install_stages_binary_layout_and_generated_app_key_on_first_run() {
    let root = tempfile::tempdir().expect("tempdir");
    let source = root.path().join("tmp/my-app-v1");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, b"binary-v1").unwrap();

    let bin_dir = root.path().join("opt/my-app/bin");
    let workdir = root.path().join("var/lib/my-app");
    let mut table = Table::new(["item", "path", "state"]);

    let (target, changed) = stage_install_files(
        &test_app("production"),
        &source,
        &bin_dir,
        &workdir,
        "my-app",
        &mut table,
    )
    .expect("first install succeeds");

    assert!(changed);
    assert_eq!(target, bin_dir.join("my-app"));
    assert_eq!(std::fs::read(&target).unwrap(), b"binary-v1");
    assert!(!prev_path(&target).exists());
    assert!(workdir.join("logs").is_dir());

    let dotenv = std::fs::read_to_string(workdir.join(".env")).expect(".env");
    assert!(dotenv.contains("KXED_ENV=production\n"), "{dotenv}");
    let key_line = dotenv
        .lines()
        .find(|line| line.starts_with("KXED__APP__KEY="))
        .expect("auto-generated KXED__APP__KEY");
    let key = key_line.strip_prefix("KXED__APP__KEY=").unwrap();
    assert!(kxed_core::crypto::AppKey::from_base64(key).is_ok());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }
}

#[test]
fn install_preserves_existing_dotenv_and_skips_copy_for_same_binary() {
    let root = tempfile::tempdir().expect("tempdir");
    let bin_dir = root.path().join("bin");
    let workdir = root.path().join("work");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::create_dir_all(&workdir).unwrap();

    let installed = bin_dir.join("demo");
    std::fs::write(&installed, b"same-binary").unwrap();
    let custom_env = "KXED_ENV=staging\nKXED__APP__KEY=custom-keep\n";
    std::fs::write(workdir.join(".env"), custom_env).unwrap();

    // 同路径运行（source == target）应跳过复制记 exists，且保留已有 .env
    let mut table = Table::new(["item", "path", "state"]);
    let (_target, changed) = stage_install_files(
        &test_app("staging"),
        &installed,
        &bin_dir,
        &workdir,
        "demo",
        &mut table,
    )
    .expect("same-path install succeeds");

    assert!(!changed);
    assert!(!prev_path(&installed).exists());
    assert_eq!(
        std::fs::read_to_string(workdir.join(".env")).unwrap(),
        custom_env
    );
    let rows = table.to_json();
    assert_eq!(rows[0]["item"], "binary");
    assert_eq!(rows[0]["state"], "exists");
}

#[test]
fn install_atomically_replaces_binary_and_backs_up_previous_version() {
    let root = tempfile::tempdir().expect("tempdir");
    let v1 = root.path().join("v1");
    let v2 = root.path().join("v2");
    std::fs::write(&v1, b"version-1").unwrap();
    std::fs::write(&v2, b"version-2-new").unwrap();
    let target = root.path().join("bin/demo");

    let mut first = Table::new(["item", "path", "state"]);
    assert_eq!(install_binary(&v1, &target, &mut first).unwrap(), "created");

    let mut upgrade = Table::new(["item", "path", "state"]);
    assert_eq!(
        install_binary(&v2, &target, &mut upgrade).unwrap(),
        "updated"
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"version-2-new");
    let backup = prev_path(&target);
    assert_eq!(std::fs::read(&backup).unwrap(), b"version-1");
    let rows = upgrade.to_json();
    assert_eq!(rows[0]["item"], "backup");
    assert_eq!(rows[0]["state"], "created");
    assert_eq!(rows[1]["item"], "binary");
    assert_eq!(rows[1]["state"], "updated");
}

#[test]
fn install_default_paths_match_platform_and_user_flag() {
    let (user_bin, user_work) = default_paths("demo", true).expect("user paths");
    assert!(user_bin.ends_with(".local/bin"), "{user_bin:?}");
    assert!(user_work.ends_with(".local/share/demo"), "{user_work:?}");
}
