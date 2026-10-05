use super::patched::{patched_packages, render_lock};
use serde_json::json;
use std::path::Path;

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
