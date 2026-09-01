use std::path::PathBuf;
use std::process::Command;

#[test]
fn renamed_dependencies_own_macro_expansion() {
    run_fixture("renamed-event");
    run_fixture("renamed-facade");
    run_fixture("renamed-resident");
    run_fixture("renamed-task");
}

fn run_fixture(name: &str) {
    let manifest =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}/Cargo.toml"));
    let target =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/macro-{name}"));
    let status = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "--locked", "--manifest-path"])
        .arg(manifest)
        .env("CARGO_TARGET_DIR", target)
        .status()
        .unwrap_or_else(|error| panic!("run {name} consumer: {error}"));
    assert!(status.success());
}
