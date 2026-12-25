use super::audit_command;
use super::patched::{patched_packages, render_lock};
use serde_json::json;
use std::path::Path;

/// 三份锁共用同一组参数：任何一份漏掉 `--deny unsound --deny yanked`，这两类就只是告警。
#[test]
fn every_lockfile_is_audited_with_unsound_and_yanked_denied() {
    for root in ["/repo", "/two words/项目", "/dir/--deny"] {
        let patched = format!("{root}/target/advisory/third-party.lock");
        for lock in ["Cargo.lock", "fuzz/Cargo.lock", &patched] {
            let command = audit_command(Path::new(root), lock);
            let args: Vec<_> = command.get_args().collect();
            assert_eq!(command.get_program(), "cargo");
            assert_eq!(
                args,
                [
                    "audit", "--deny", "unsound", "--deny", "yanked", "--file", lock
                ]
            );
            assert_eq!(command.get_current_dir(), Some(Path::new(root)));
        }
    }
}

#[test]
fn only_path_packages_under_third_party_count_as_patched_upstream_crates() {
    let metadata = json!({"packages": [
        {"name": "kxed-fred", "version": "0.0.1-alpha", "source": null, "manifest_path": "/repo/third_party/fred/Cargo.toml", "metadata": {"kxed": {"upstream": "fred", "upstream-version": "10.1.0"}}},
        {"name": "kxed-core", "version": "0.0.1-alpha", "source": null, "manifest_path": "/repo/crates/core/Cargo.toml", "metadata": null},
        {"name": "serde", "version": "1.0.228", "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "/registry/serde-1.0.228/Cargo.toml", "metadata": null},
    ]});
    let packages = patched_packages(&metadata, Path::new("/repo/third_party")).unwrap();
    let lock = render_lock(&packages);
    assert!(
        lock.contains("name = \"fred\"\nversion = \"10.1.0\"\n"),
        "{lock}"
    );
    assert!(!lock.contains("kxed-fred"), "{lock}");
}

/// 回退到包名会让合成锁审计 crates.io 上不存在的 kxed-fred，等于什么都没审。
#[test]
fn a_third_party_package_without_an_upstream_name_fails_the_audit() {
    let metadata = json!({"packages": [
        {"name": "kxed-chitchat", "version": "0.14.0", "source": null, "manifest_path": "/repo/third_party/chitchat/Cargo.toml", "metadata": null},
    ]});
    let error = patched_packages(&metadata, Path::new("/repo/third_party")).unwrap_err();
    assert!(error.to_string().contains("kxed-chitchat"), "{error}");
    assert!(
        error.to_string().contains("package.metadata.kxed.upstream"),
        "{error}"
    );
}

#[test]
fn the_synthetic_lockfile_names_each_patch_as_its_crates_io_release() {
    let packages = [("chitchat", "0.14.0"), ("fred", "10.1.0")]
        .map(|(name, version)| (name.to_owned(), version.to_owned()))
        .into_iter()
        .collect();
    let lock = render_lock(&packages);
    assert!(lock.starts_with("version = 4\n"), "{lock}");
    assert_eq!(lock.matches("[[package]]").count(), 2, "{lock}");
    assert!(lock.contains("name = \"chitchat\"\nversion = \"0.14.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"), "{lock}");
}
