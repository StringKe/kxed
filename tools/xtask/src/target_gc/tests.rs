use super::discover::{discover_targets, parse_artifact_hashes};
use super::incremental::split_incremental_name;
use super::sweep::{Policy, clean_target, split_hex_hash};
use super::{DEFAULT_MAX_BYTES, Options, format_bytes, run_in_root};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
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
            max_bytes: Some(DEFAULT_MAX_BYTES),
        }
    );
    assert_eq!(
        Options::parse(&[
            "--dry-run".into(),
            "--keep".into(),
            "1".into(),
            "--keep-bins".into(),
            "0".into(),
            "--max-gib".into(),
            "12".into(),
        ])
        .unwrap(),
        Options {
            dry_run: true,
            keep: 1,
            keep_bins: 0,
            max_bytes: Some(12 * 1024 * 1024 * 1024),
        }
    );
    assert_eq!(
        Options::parse(&["--max-gib".into(), "0".into()])
            .unwrap()
            .max_bytes,
        None
    );
    assert_eq!(
        Options::parse(&["--max-bytes".into(), "4096".into()])
            .unwrap()
            .max_bytes,
        Some(4096)
    );
    assert!(Options::parse(&["--keep".into()]).is_err());
    assert!(Options::parse(&["--keep-bins".into()]).is_err());
    assert!(Options::parse(&["--max-gib".into()]).is_err());
    assert!(Options::parse(&["--max-bytes".into()]).is_err());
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
    let empty = HashSet::new();
    let (dry, _) = clean_target(
        temp.path(),
        &empty,
        &live,
        Policy {
            keep: 1,
            keep_bins: 1,
            dry_run: true,
        },
        true,
    )
    .unwrap();
    assert_eq!(dry.entries, 3);
    assert_eq!(dry.bytes, 200);
    assert!(deps.join("libfoo-2222222222222222.rlib").exists());

    let (applied, _) = clean_target(
        temp.path(),
        &empty,
        &live,
        Policy {
            keep: 1,
            keep_bins: 1,
            dry_run: false,
        },
        true,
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
    let empty = HashSet::new();
    let (report, _) = clean_target(
        temp.path(),
        &empty,
        &live,
        Policy {
            keep: 2,
            keep_bins: 1,
            dry_run: false,
        },
        true,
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
fn cleans_incremental_kache_auto_and_dot_prefixed_incremental_dirs() {
    let temp = tempdir().unwrap();
    let kache_v2 = temp.path().join("debug/incremental.kache-auto/v2");
    let custom_inc = temp.path().join("debug/incremental.custom");

    let old_unit =
        kache_v2.join("000e509ae8538dc62923bf5082ea8e48032aa690b3395324d50530eab4710dab");
    let new_unit =
        kache_v2.join("0033bee92fc49700cc7c97e09719b0c552bfa2b124ffad053529245a70f20e41");
    let orphan_old =
        kache_v2.join("1111111111111111111111111111111111111111111111111111111111111111");
    let orphan_new =
        kache_v2.join("2222222222222222222222222222222222222222222222222222222222222222");

    write_file(&old_unit.join("rustc/kxed_core-1aaaaaaaaaaaa/dep.bin"), 400);
    write_file(&old_unit.join("state.json"), 50);
    write_file(&orphan_old.join("state.json"), 30);
    write_file(&custom_inc.join("kxed_view-1aaaaaaaaaaaa/session"), 120);
    thread::sleep(Duration::from_millis(20));

    write_file(&new_unit.join("rustc/kxed_core-2bbbbbbbbbbbb/dep.bin"), 400);
    write_file(&new_unit.join("state.json"), 50);
    write_file(&orphan_new.join("state.json"), 30);
    write_file(&custom_inc.join("kxed_view-2bbbbbbbbbbbb/session"), 120);

    let empty = HashSet::new();
    let live = HashSet::new();
    let (dry, candidates) = clean_target(
        temp.path(),
        &empty,
        &live,
        Policy {
            keep: 1,
            keep_bins: 1,
            dry_run: true,
        },
        true,
    )
    .unwrap();
    assert_eq!(dry.entries, 3);
    assert_eq!(dry.bytes, 450 + 30 + 120);
    assert_eq!(candidates.len(), 3);
    assert!(old_unit.exists());
    assert!(orphan_old.exists());

    let (applied, _) = clean_target(
        temp.path(),
        &empty,
        &live,
        Policy {
            keep: 1,
            keep_bins: 1,
            dry_run: false,
        },
        true,
    )
    .unwrap();
    assert_eq!(applied, dry);
    assert!(!old_unit.exists());
    assert!(new_unit.exists());
    assert!(!orphan_old.exists());
    assert!(orphan_new.exists());
    assert!(!custom_inc.join("kxed_view-1aaaaaaaaaaaa").exists());
    assert!(custom_inc.join("kxed_view-2bbbbbbbbbbbb").exists());
}

#[test]
fn discovers_auxiliary_standalone_and_worktree_targets_while_skipping_local() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let main_target = root.join("target");
    fs::create_dir_all(root.join(".claude/worktrees/wt-alpha/target/debug/deps")).unwrap();
    fs::create_dir_all(root.join(".claude/worktrees/wt-beta/target/debug/deps")).unwrap();
    fs::create_dir_all(root.join(".local/work/scratch/target/debug/deps")).unwrap();

    let dirs: Vec<_> = discover_targets(root, &main_target)
        .into_iter()
        .map(|scope| scope.dir)
        .collect();

    assert!(dirs.contains(&main_target));
    assert!(dirs.contains(&main_target.join("push-check")));
    assert!(dirs.contains(&main_target.join("clippy-backends")));
    assert!(dirs.contains(&main_target.join("tests")));
    assert!(dirs.contains(&main_target.join("doc")));
    assert!(dirs.contains(&root.join("fuzz/target")));
    assert!(dirs.contains(&root.join("desktop/target")));
    assert!(dirs.contains(&root.join(".claude/worktrees/wt-alpha/target")));
    assert!(dirs.contains(&root.join(".claude/worktrees/wt-beta/target")));
    assert!(!dirs.iter().any(|dir| dir.starts_with(root.join(".local"))));
}

#[test]
fn inventories_sweeps_and_enforces_budget_across_all_build_scopes() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let main_target = root.join("target");

    write_file(&main_target.join("doc/index.html"), 200);
    write_file(
        &main_target.join("push-check/debug/deps/liba-1111111111111111.rlib"),
        300,
    );
    write_file(
        &main_target.join("clippy-backends/kxed/debug/deps/libb-1111111111111111.rlib"),
        350,
    );
    write_file(
        &main_target.join("tests/trybuild/debug/deps/libc-1111111111111111.rlib"),
        250,
    );
    write_file(
        &root.join(".claude/worktrees/wt-1/target/debug/deps/libd-1111111111111111.rlib"),
        400,
    );
    write_file(
        &main_target.join(
            "debug/incremental.kache-auto/v2/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/rustc/kxed-1aaaaaaaaaaaa/dep.bin",
        ),
        500,
    );
    let local_report = root.join(".local/work/report.md");
    write_file(&local_report, 1000);
    thread::sleep(Duration::from_millis(20));

    write_file(
        &main_target.join("push-check/debug/deps/liba-2222222222222222.rlib"),
        300,
    );
    write_file(
        &main_target.join(
            "debug/incremental.kache-auto/v2/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/rustc/kxed-2bbbbbbbbbbbb/dep.bin",
        ),
        500,
    );

    let expected_inventory = 200 + 300 + 350 + 250 + 400 + 500 + 300 + 500;
    let dry_options = Options {
        dry_run: true,
        keep: 1,
        keep_bins: 1,
        max_bytes: Some(1000),
    };
    let dry = run_in_root(root, &main_target, &dry_options, false).unwrap();
    assert_eq!(dry.before_bytes, expected_inventory);
    assert_eq!(dry.sweep.bytes, 300 + 500);
    assert!(dry.budget.bytes >= 1000);
    assert!(dry.remaining_bytes() <= 1000);
    assert!(main_target.join("doc/index.html").exists());
    assert!(local_report.exists());

    let apply_options = Options {
        dry_run: false,
        ..dry_options
    };
    let applied = run_in_root(root, &main_target, &apply_options, false).unwrap();
    assert_eq!(applied, dry);
    assert!(!main_target.join("doc").exists());
    assert!(
        !main_target
            .join("push-check/debug/deps/liba-1111111111111111.rlib")
            .exists()
    );
    assert!(local_report.exists());
    assert!(
        main_target
            .join("debug/incremental.kache-auto/v2/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
            .exists()
    );
}

#[test]
fn formats_byte_sizes_human_readably() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(2048), "2.00 KiB");
    assert_eq!(format_bytes(1024 * 1024 * 1024), "1.00 GiB");
}

fn write_file(path: &Path, len: usize) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, vec![0u8; len]).unwrap();
}
