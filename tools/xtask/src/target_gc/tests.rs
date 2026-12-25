use super::sweep::{Policy, clean_target, split_hex_hash, split_incremental_name};
use super::{Options, format_bytes, parse_artifact_hashes};
use std::collections::HashSet;
use std::fs;
use std::thread;
use std::time::Duration;
use tempfile::tempdir;

#[test]
fn options_parse_defaults_and_flags() {
    assert_eq!(
        Options::parse(&[]).unwrap(),
        Options {
            dry_run: false,
            keep: 2,
            keep_bins: 1,
        }
    );
    assert_eq!(
        Options::parse(&[
            "--dry-run".into(),
            "--keep".into(),
            "1".into(),
            "--keep-bins".into(),
            "0".into(),
        ])
        .unwrap(),
        Options {
            dry_run: true,
            keep: 1,
            keep_bins: 0,
        }
    );
    assert!(Options::parse(&["--keep".into()]).is_err());
    assert!(Options::parse(&["--keep-bins".into()]).is_err());
    assert!(Options::parse(&["--unknown".into()]).is_err());
}

#[test]
fn splits_artifact_hex_hashes_and_incremental_names() {
    assert_eq!(
        split_hex_hash("/work/target/debug/deps/libtokio-0123456789abcdef.rlib"),
        Some(("libtokio", "0123456789abcdef"))
    );
    assert_eq!(
        split_hex_hash("ipc-0123456789abcdef.dSYM"),
        Some(("ipc", "0123456789abcdef"))
    );
    assert_eq!(
        split_hex_hash("ipc-0123456789abcdef"),
        Some(("ipc", "0123456789abcdef"))
    );
    assert_eq!(
        split_hex_hash("xtask-1cd906886076ff23.1rp9qgnbymyvujav3yez116f3.0ek21ho.rcgu.o"),
        Some(("xtask", "1cd906886076ff23"))
    );
    assert_eq!(
        split_hex_hash("libfoo-0123456789abcdef.o"),
        Some(("libfoo", "0123456789abcdef"))
    );
    assert_eq!(split_hex_hash("plain-file.txt"), None);
    assert_eq!(
        split_incremental_name("kxed_runtime-1dmypq990je5y"),
        Some(("kxed_runtime", "1dmypq990je5y"))
    );
    assert_eq!(split_incremental_name("short-abc"), None);
}

#[test]
fn parses_live_hashes_from_cargo_json() {
    let stdout = concat!(
        "{\"reason\":\"compiler-artifact\",\"filenames\":[\"/t/deps/libkxed-aaaaaaaaaaaaaaaa.rmeta\"],\"executable\":\"/t/deps/kxed-bbbbbbbbbbbbbbbb\"}\n",
        "{\"reason\":\"build-finished\",\"success\":true}\n"
    );
    let hashes = parse_artifact_hashes(stdout);
    assert!(hashes.contains("aaaaaaaaaaaaaaaa"));
    assert!(hashes.contains("bbbbbbbbbbbbbbbb"));
    assert_eq!(hashes.len(), 2);
}

#[test]
fn preserves_live_hashes_and_newest_generations_while_pruning_stale_ones() {
    let temp = tempdir().unwrap();
    let deps = temp.path().join("debug/deps");
    let inc = temp.path().join("debug/incremental");
    fs::create_dir_all(&deps).unwrap();
    fs::create_dir_all(&inc).unwrap();

    fs::write(deps.join("libfoo-1111111111111111.rlib"), vec![0u8; 100]).unwrap();
    fs::create_dir_all(inc.join("foo-1aaaaaaaaaaaa")).unwrap();
    fs::write(inc.join("foo-1aaaaaaaaaaaa/session"), vec![0u8; 50]).unwrap();
    thread::sleep(Duration::from_millis(20));

    fs::write(deps.join("libfoo-2222222222222222.rlib"), vec![0u8; 100]).unwrap();
    fs::create_dir_all(inc.join("foo-2bbbbbbbbbbbb")).unwrap();
    fs::write(inc.join("foo-2bbbbbbbbbbbb/session"), vec![0u8; 50]).unwrap();
    thread::sleep(Duration::from_millis(20));

    fs::write(deps.join("libfoo-3333333333333333.rlib"), vec![0u8; 100]).unwrap();
    fs::create_dir_all(inc.join("foo-3cccccccccccc")).unwrap();
    fs::write(inc.join("foo-3cccccccccccc/session"), vec![0u8; 50]).unwrap();

    let live = HashSet::from(["1111111111111111".to_owned()]);
    let dry = clean_target(
        temp.path(),
        &live,
        Policy {
            keep: 1,
            keep_bins: 1,
            dry_run: true,
        },
    )
    .unwrap();
    assert_eq!(dry.entries, 3);
    assert_eq!(dry.bytes, 200);
    assert!(deps.join("libfoo-2222222222222222.rlib").exists());

    let applied = clean_target(
        temp.path(),
        &live,
        Policy {
            keep: 1,
            keep_bins: 1,
            dry_run: false,
        },
    )
    .unwrap();
    assert_eq!(applied, dry);
    assert!(deps.join("libfoo-1111111111111111.rlib").exists());
    assert!(!deps.join("libfoo-2222222222222222.rlib").exists());
    assert!(deps.join("libfoo-3333333333333333.rlib").exists());
    assert!(!inc.join("foo-1aaaaaaaaaaaa").exists());
    assert!(!inc.join("foo-2bbbbbbbbbbbb").exists());
    assert!(inc.join("foo-3cccccccccccc").exists());
}

#[test]
fn prunes_stale_test_binaries_rcgu_objects_and_temp_streams() {
    let temp = tempdir().unwrap();
    let deps = temp.path().join("debug/deps");
    let examples = temp.path().join("debug/examples");
    fs::create_dir_all(&deps).unwrap();
    fs::create_dir_all(&examples).unwrap();

    fs::write(deps.join("integration-1111111111111111"), vec![0u8; 500]).unwrap();
    fs::write(
        deps.join("integration-1111111111111111.abc123.001.rcgu.o"),
        vec![0u8; 200],
    )
    .unwrap();
    fs::write(deps.join("libbar-1111111111111111.rlib"), vec![0u8; 100]).unwrap();
    fs::write(examples.join("demo-1111111111111111"), vec![0u8; 300]).unwrap();
    fs::write(deps.join("xtask-aaaa.temp-stream-123456"), vec![0u8; 50]).unwrap();
    thread::sleep(Duration::from_millis(20));

    fs::write(deps.join("integration-2222222222222222"), vec![0u8; 500]).unwrap();
    fs::write(
        deps.join("integration-2222222222222222.def456.002.rcgu.o"),
        vec![0u8; 200],
    )
    .unwrap();
    fs::write(deps.join("libbar-2222222222222222.rlib"), vec![0u8; 100]).unwrap();
    fs::write(examples.join("demo-2222222222222222"), vec![0u8; 300]).unwrap();

    let live = HashSet::new();
    let report = clean_target(
        temp.path(),
        &live,
        Policy {
            keep: 2,
            keep_bins: 1,
            dry_run: false,
        },
    )
    .unwrap();
    assert_eq!(report.entries, 4);
    assert_eq!(report.bytes, 500 + 200 + 300 + 50);
    assert!(!deps.join("integration-1111111111111111").exists());
    assert!(
        !deps
            .join("integration-1111111111111111.abc123.001.rcgu.o")
            .exists()
    );
    assert!(deps.join("integration-2222222222222222").exists());
    assert!(
        deps.join("integration-2222222222222222.def456.002.rcgu.o")
            .exists()
    );
    assert!(deps.join("libbar-1111111111111111.rlib").exists());
    assert!(deps.join("libbar-2222222222222222.rlib").exists());
    assert!(!examples.join("demo-1111111111111111").exists());
    assert!(examples.join("demo-2222222222222222").exists());
    assert!(!deps.join("xtask-aaaa.temp-stream-123456").exists());
}

#[test]
fn formats_byte_sizes_human_readably() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(2048), "2.00 KiB");
    assert_eq!(format_bytes(1024 * 1024 * 1024), "1.00 GiB");
}
