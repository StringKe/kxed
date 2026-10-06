use super::audit_command;
use super::patched::{patched_packages, render_lock};
use serde_json::json;
use std::path::Path;

/// 三份锁共用同一组参数：任何一份漏掉 `--deny warnings`，unmaintained 与 yanked 就只是告警。
#[test]
fn every_lockfile_is_audited_with_warnings_denied() {
    for lock in [
        "Cargo.lock",
        "fuzz/Cargo.lock",
        "/repo/target/advisory/third-party.lock",
    ] {
        let command = audit_command(Path::new("/repo"), lock);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(command.get_program(), "cargo");
        assert_eq!(args, ["audit", "--deny", "warnings", "--file", lock]);
        assert_eq!(command.get_current_dir(), Some(Path::new("/repo")));
    }
}

#[test]
fn only_path_packages_under_third_party_count_as_patched_upstream_crates() {
    let metadata = json!({"packages": [
        {"name": "fred", "version": "10.1.0", "source": null, "manifest_path": "/repo/third_party/fred/Cargo.toml"},
        {"name": "kxed-core", "version": "0.1.0", "source": null, "manifest_path": "/repo/crates/core/Cargo.toml"},
        {"name": "serde", "version": "1.0.228", "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "/registry/serde-1.0.228/Cargo.toml"},
    ]});
    let packages = patched_packages(&metadata, Path::new("/repo/third_party"));
    assert_eq!(
        packages.into_iter().collect::<Vec<_>>(),
        [("fred".to_owned(), "10.1.0".to_owned())]
    );
}

#[test]
fn the_synthetic_lockfile_names_each_patch_as_its_crates_io_release() {
    let packages = [("chitchat", "0.13.0"), ("fred", "10.1.0")]
        .map(|(name, version)| (name.to_owned(), version.to_owned()))
        .into_iter()
        .collect();
    let lock = render_lock(&packages);
    assert!(lock.starts_with("version = 4\n"), "{lock}");
    assert_eq!(lock.matches("[[package]]").count(), 2, "{lock}");
    assert!(lock.contains("name = \"chitchat\"\nversion = \"0.13.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"), "{lock}");
}
