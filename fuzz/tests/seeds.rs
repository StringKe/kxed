use kxed_fuzz::{seeds, TARGETS};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// `cargo xtask fuzz run` 设置 `KXED_FUZZ_SEED_DIR`，种子写成 `<dir>/<target>/seed-<n>` 作为初始语料。
#[test]
fn every_target_has_a_valid_seed_and_seeds_are_written_to_the_requested_corpus() {
    let out = std::env::var_os("KXED_FUZZ_SEED_DIR").map(PathBuf::from);
    let mut accepted: BTreeMap<&str, usize> = TARGETS.iter().map(|(name, _)| (*name, 0)).collect();
    let mut written: BTreeMap<&str, usize> = BTreeMap::new();
    for (target, bytes) in seeds() {
        let (_, entry) = TARGETS
            .iter()
            .find(|(name, _)| *name == target)
            .unwrap_or_else(|| panic!("seed for unknown target {target}"));
        if entry(&bytes) {
            *accepted.get_mut(target).expect("listed target") += 1;
        }
        if let Some(dir) = &out {
            let index = written.entry(target).or_default();
            let dir = dir.join(target);
            std::fs::create_dir_all(&dir).expect("corpus directory");
            std::fs::write(dir.join(format!("seed-{index}")), &bytes).expect("seed file");
            *index += 1;
        }
    }
    let missing: Vec<&str> = accepted
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(name, _)| *name)
        .collect();
    assert!(
        missing.is_empty(),
        "targets without an accepted seed: {missing:?}"
    );
}

/// target 表与 `fuzz_targets/` 下的 bin 一一对应，漏登记的 target 不会被种子测试覆盖。
#[test]
fn the_target_table_matches_the_fuzz_binaries() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz_targets");
    let mut binaries: Vec<String> = std::fs::read_dir(dir)
        .expect("fuzz_targets directory")
        .map(|entry| entry.expect("directory entry").path())
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_string()))
        .collect();
    binaries.sort();
    let table: Vec<&str> = TARGETS.iter().map(|(name, _)| *name).collect();
    assert_eq!(binaries, table);
}
