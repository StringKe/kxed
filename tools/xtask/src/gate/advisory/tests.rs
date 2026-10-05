use super::patched::{patched_packages, render_lock};
use super::{fuzz_lock_needs_ignore, require_unreachable, tree_command};
use serde_json::json;
use std::path::Path;

#[test]
fn the_advisory_step_rejects_an_active_lock_only_path() {
    assert!(require_unreachable(true, "", "warning: nothing to print.\n").is_ok());
    let active = "rkyv v0.7.46\n`-- sqlx-postgres v0.8.6\n";
    let error = require_unreachable(true, active, "").unwrap_err();
    assert!(
        error.to_string().contains("active dependency path"),
        "{error}"
    );
}

#[test]
fn the_advisory_step_fails_when_cargo_tree_cannot_prove_the_package_lock_only() {
    let gone = "error: package ID specification `rkyv@0.7.46` did not match any packages\n";
    let error = require_unreachable(false, "", gone).unwrap_err();
    assert!(error.to_string().contains("must be removed"), "{error}");
    let broken = "error: failed to download `rkyv v0.7.46`\n";
    let error = require_unreachable(false, "", broken).unwrap_err();
    assert!(error.to_string().contains("could not prove"), "{error}");
}

#[test]
fn the_advisory_reachability_probe_refuses_to_rewrite_a_stale_lockfile() {
    for manifest in [None, Some("fuzz/Cargo.toml")] {
        let tree = tree_command(manifest);
        let args: Vec<_> = tree.get_args().collect();
        assert_eq!(tree.get_program(), "cargo");
        assert_eq!(args.first().copied(), Some(std::ffi::OsStr::new("tree")));
        assert!(args.contains(&std::ffi::OsStr::new("--locked")), "{args:?}");
    }
}

#[test]
fn the_fuzz_lock_is_audited_without_the_ignore_unless_it_holds_the_lock_only_package() {
    let gone = "error: package ID specification `rkyv@0.7.46` did not match any packages\n";
    assert!(!fuzz_lock_needs_ignore(false, "", gone).unwrap());
    assert!(fuzz_lock_needs_ignore(true, "", "").unwrap());
    let active = "rkyv v0.7.46\n`-- kxed-fuzz v0.0.0\n";
    assert!(fuzz_lock_needs_ignore(true, active, "").is_err());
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
