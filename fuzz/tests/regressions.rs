use kxed_fuzz::TARGETS;
use std::path::Path;

/// `cargo xtask fuzz run` 先跑本 crate 的测试，每个 fuzz job 因此在变异前回放全部已知崩溃样本。
#[test]
fn every_recorded_crash_input_replays_without_panicking() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("regressions");
    let mut replayed = 0;
    let mut panicked = Vec::new();
    for target in std::fs::read_dir(&root).expect("fuzz/regressions directory") {
        let target = target.expect("directory entry").path();
        let name = target
            .file_name()
            .and_then(|name| name.to_str())
            .expect("UTF-8 target directory");
        let (_, entry) = TARGETS
            .iter()
            .find(|(known, _)| *known == name)
            .unwrap_or_else(|| panic!("fuzz/regressions/{name} names no fuzz target"));
        let mut inputs: Vec<_> = std::fs::read_dir(&target)
            .expect("target directory")
            .map(|input| input.expect("directory entry").path())
            .collect();
        inputs.sort();
        for input in inputs {
            let bytes = std::fs::read(&input).expect("regression input");
            if std::panic::catch_unwind(|| entry(&bytes)).is_err() {
                panicked.push(input.display().to_string());
            }
            replayed += 1;
        }
    }
    assert!(replayed > 0, "fuzz/regressions holds no inputs");
    assert!(
        panicked.is_empty(),
        "regression inputs panicked: {panicked:#?}"
    );
}
