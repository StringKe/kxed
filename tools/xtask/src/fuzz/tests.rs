use super::lock::{compat_class, drift};
use super::run::{Options, select};
use super::stats::{Stats, verdict};
use super::{Target, parse_targets};
use serde_json::{Value, json};

#[test]
fn output_handles_broken_pipe_without_hiding_other_errors() {
    use std::io::{self, Write};

    struct Failing(io::ErrorKind);
    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(self.0))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut output = Vec::new();
    assert!(super::run::write_line(&mut output, "PASS target").unwrap());
    assert_eq!(output, b"PASS target\n");
    assert!(
        !super::run::write_line(&mut Failing(io::ErrorKind::BrokenPipe), "FAIL target").unwrap()
    );
    let error =
        super::run::write_line(&mut Failing(io::ErrorKind::PermissionDenied), "PASS target")
            .unwrap_err();
    assert_eq!(
        error.downcast_ref::<io::Error>().unwrap().kind(),
        io::ErrorKind::PermissionDenied
    );
}

const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn lock(packages: &[(&str, &str, Option<&str>)]) -> Value {
    let packages: Vec<Value> = packages
        .iter()
        .map(|(name, version, source)| json!({"name": name, "version": version, "source": source}))
        .collect();
    json!({ "packages": packages })
}

fn fuzz_package(max_len: Value) -> Value {
    json!({ "packages": [{
        "name": "kxed-fuzz",
        "metadata": { "cargo-fuzz": true, "kxed-fuzz": { "max-len": max_len } },
        "targets": [
            { "name": "zeta", "kind": ["bin"] },
            { "name": "alpha", "kind": ["bin"] },
            { "name": "seeds", "kind": ["test"] }
        ]
    }]})
}

#[test]
fn run_options_default_to_every_target_and_parse_repeated_targets() {
    let defaults = Options::parse(&[]).unwrap();
    assert_eq!((defaults.seconds, defaults.targets.len()), (60, 0));
    assert!(defaults.jobs >= 1);
    let options = Options::parse(&strings(&[
        "--seconds",
        "300",
        "--target",
        "a",
        "--target",
        "b",
        "--jobs",
        "4",
    ]))
    .unwrap();
    assert_eq!(
        options,
        Options {
            seconds: 300,
            targets: strings(&["a", "b"]),
            jobs: 4
        }
    );
}

#[test]
fn run_options_reject_missing_zero_and_unknown_flags() {
    for args in [
        &["--seconds"][..],
        &["--seconds", "0"],
        &["--jobs", "x"],
        &["--fast", "1"],
    ] {
        assert!(Options::parse(&strings(args)).is_err(), "{args:?}");
    }
}

#[test]
fn targets_come_from_bin_targets_with_max_len_overrides() {
    let targets = parse_targets(&fuzz_package(json!({ "zeta": 70000 }))).unwrap();
    assert_eq!(
        targets,
        vec![
            Target {
                name: "alpha".into(),
                max_len: 4096
            },
            Target {
                name: "zeta".into(),
                max_len: 70000
            }
        ]
    );
    let selected = select(targets, &strings(&["zeta"])).unwrap();
    assert_eq!(selected.len(), 1);
}

#[test]
fn a_max_len_for_a_missing_target_or_an_unknown_selection_fails() {
    assert!(parse_targets(&fuzz_package(json!({ "gone": 10 }))).is_err());
    assert!(parse_targets(&fuzz_package(json!({ "zeta": 0 }))).is_err());
    let targets = parse_targets(&fuzz_package(json!({}))).unwrap();
    assert!(select(targets, &strings(&["nope"])).is_err());
}

#[test]
fn the_shared_packages_must_keep_the_root_version_and_source() {
    let root = lock(&[
        ("bytes", "1.12.1", Some(REGISTRY)),
        ("kxed-event", "0.0.1-alpha", None),
        ("syn", "1.0.109", Some(REGISTRY)),
        ("syn", "2.0.100", Some(REGISTRY)),
    ]);
    let same = lock(&[
        ("bytes", "1.12.1", Some(REGISTRY)),
        ("kxed-event", "0.0.1-alpha", None),
        ("syn", "2.0.100", Some(REGISTRY)),
        ("libfuzzer-sys", "0.4.13", Some(REGISTRY)),
    ]);
    assert!(drift(&root, &same).unwrap().is_empty());
    let bumped = lock(&[
        ("bytes", "1.13.0", Some(REGISTRY)),
        ("syn", "2.0.101", Some(REGISTRY)),
    ]);
    let problems = drift(&root, &bumped).unwrap();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[0].contains("bytes 1.13.0") && problems[0].contains("1.12.1"),
        "{problems:?}"
    );
}

#[test]
fn a_registry_copy_of_a_patched_path_package_is_drift_but_a_new_major_is_fuzz_only() {
    let root = lock(&[
        ("sqlx-core", "0.9.0", None),
        ("arbitrary", "0.4.7", Some(REGISTRY)),
    ]);
    let unpatched = lock(&[
        ("sqlx-core", "0.9.0", Some(REGISTRY)),
        ("arbitrary", "1.4.2", Some(REGISTRY)),
    ]);
    let problems = drift(&root, &unpatched).unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("sqlx-core"), "{problems:?}");
}

#[test]
fn compatibility_classes_follow_cargo_semver_rules() {
    assert_eq!(compat_class("1.12.1"), "1");
    assert_eq!(compat_class("0.4.13"), "0.4");
    assert_eq!(compat_class("0.0.3"), "0.0.3");
    assert_eq!(compat_class("2.0.0-rc.1"), "2");
}

#[test]
fn final_stats_and_the_last_status_line_are_parsed() {
    let log = "#2\tINITED cov: 38 ft: 38 corp: 1/1b exec/s: 0 rss: 45Mb\n#16933\tDONE   cov: 127 ft: 127 corp: 51/307b lim: 128 exec/s: 1539 rss: 51Mb\nstat::number_of_executed_units: 16933\nstat::average_exec_per_sec:     1539\n";
    assert_eq!(
        Stats::parse(log),
        Stats {
            executed: Some(16933),
            cov: Some(127),
            corpus: Some(51)
        }
    );
    assert_eq!(Stats::parse("no stats"), Stats::default());
}

#[test]
fn findings_failures_missing_stats_and_slow_targets_fail() {
    let healthy = Stats {
        executed: Some(20_000),
        cov: Some(10),
        corpus: Some(3),
    };
    assert!(verdict(true, &[], &healthy, 60).is_ok());
    assert!(
        verdict(true, &strings(&["crash-abc"]), &healthy, 60)
            .unwrap_err()
            .contains("crash-abc")
    );
    assert!(verdict(false, &[], &healthy, 60).is_err());
    assert!(
        verdict(true, &[], &Stats::default(), 60)
            .unwrap_err()
            .contains("no final stats")
    );
    assert!(
        verdict(true, &[], &healthy, 600)
            .unwrap_err()
            .contains("below the floor")
    );
}

/// gate 的 fuzz-check 要在 fuzz 自己的 nightly 与 `fuzz/target` 上编译 harness 与种子、回归测试。
#[test]
fn fuzz_check_compiles_every_harness_and_test_on_the_pinned_nightly() {
    let root = crate::support::workspace_root();
    let channel = super::run::channel(&root).unwrap();
    assert!(channel.starts_with("nightly-"), "{channel}");
    let command = super::check_command(&root, &channel);
    assert_eq!(command.get_program(), "rustup");
    let args: Vec<_> = command
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect();
    assert_eq!(
        args,
        [
            "run",
            channel.as_str(),
            "cargo",
            "check",
            "--locked",
            "--manifest-path",
            "fuzz/Cargo.toml",
            "--bins",
            "--tests"
        ]
    );
    let envs: Vec<_> = command.get_envs().collect();
    let name = std::ffi::OsStr::new;
    assert!(envs.contains(&(name("CARGO_TARGET_DIR"), None)));
    assert_eq!(command.get_current_dir(), Some(root.as_path()));
}

/// fuzz workspace 不在根 `cargo fmt --all` 里，fuzz-check 的格式步要拦下它自己的格式差异。
#[test]
fn fuzz_check_rejects_unformatted_fuzz_sources() {
    let directory = tempfile::tempdir().unwrap();
    let fuzz = directory.path().join("fuzz");
    std::fs::create_dir_all(fuzz.join("src")).unwrap();
    std::fs::write(
        fuzz.join("Cargo.toml"),
        "[package]\nname = \"fmt-probe\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .unwrap();
    let source = fuzz.join("src/lib.rs");
    std::fs::write(&source, "pub fn probe( )->u8{ 1 }\n").unwrap();
    let status = |root: &std::path::Path| super::fmt_command(root).output().unwrap().status;
    assert!(!status(directory.path()).success());
    std::fs::write(&source, "pub fn probe() -> u8 {\n    1\n}\n").unwrap();
    assert!(status(directory.path()).success());
}

fn graph(edges: Value) -> Value {
    let package = |name: &str, kinds: &[&str]| json!({"id": name, "name": name, "version": "1.0.0", "targets": [{"name": name, "kind": kinds}]});
    json!({
        "packages": [
            package("kxed-fuzz", &["bin"]),
            package("crc-fast", &["lib", "cdylib"]),
            package("plain", &["lib"]),
            package("built-tool", &["cdylib"]),
        ],
        "resolve": { "nodes": edges },
    })
}

fn node(id: &str, deps: &[(&str, Value)]) -> Value {
    let deps: Vec<Value> = deps
        .iter()
        .map(|(pkg, kind)| json!({"pkg": pkg, "dep_kinds": [{"kind": kind}]}))
        .collect();
    json!({"id": id, "deps": deps})
}

/// 只有沿普通依赖边到达的 cdylib 会被插桩链接；构建依赖里的 cdylib 与 fuzz 包自己的 bin 不算。
#[test]
fn a_normal_dependency_that_builds_a_cdylib_is_reported() {
    let reached = graph(json!([
        node(
            "kxed-fuzz",
            &[("plain", Value::Null), ("built-tool", json!("build"))]
        ),
        node("plain", &[("crc-fast", Value::Null)]),
        node("crc-fast", &[]),
        node("built-tool", &[]),
    ]));
    assert_eq!(
        super::cdylib::cdylib_dependencies(&reached).unwrap(),
        ["crc-fast 1.0.0"]
    );
    let clean = graph(json!([
        node(
            "kxed-fuzz",
            &[("plain", Value::Null), ("built-tool", json!("build"))]
        ),
        node("plain", &[]),
        node("built-tool", &[]),
    ]));
    assert!(
        super::cdylib::cdylib_dependencies(&clean)
            .unwrap()
            .is_empty()
    );
}
