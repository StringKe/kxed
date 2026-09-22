use std::process::Command;

#[test]
fn renamed_dependencies_own_macro_expansion() {
    run_fixture("renamed-event");
    run_fixture("renamed-facade");
    run_fixture("renamed-resident");
    run_fixture("renamed-task");
}

fn run_fixture(name: &str) {
    // Cargo 在 package 根目录运行测试，避免缓存的 binary 绑定已经移动的 checkout。
    let root = std::env::current_dir().expect("test package directory");
    let manifest = root.join(format!("tests/fixtures/{name}/Cargo.toml"));
    let target = root.join("../../target/macro-consumers");
    let status = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "--locked", "--manifest-path"])
        .arg(manifest)
        .env("CARGO_TARGET_DIR", target)
        .status()
        .unwrap_or_else(|error| panic!("run {name} consumer: {error}"));
    assert!(status.success());
}
