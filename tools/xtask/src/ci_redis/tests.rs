use super::preflight::{connect_any, resolve_env, validate_redis_url, Endpoint, REQUIRED_ENV_VARS};
use super::suites::{all_suite_names, REQUIRED_SUITES, ROLE_SPLIT_SUITE};
use super::{has_listed_tests, role_split_target_exists, Options};
use crate::support;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;

#[test]
fn required_suites_cover_task_cron_cache_outbox_and_enforce_fail_loud_flags() {
    let names: Vec<_> = REQUIRED_SUITES.iter().map(|suite| suite.name).collect();
    assert_eq!(
        names,
        vec![
            "task-redis-process",
            "task-redis-cron-process",
            "task-redis-control",
            "cache-redis",
            "outbox-redis-wakeup",
            "redis-broadcast",
            "cli-exclusive-redis",
            "durable-event-redis",
        ]
    );
    for suite in REQUIRED_SUITES {
        assert!(
            REQUIRED_ENV_VARS.contains(&suite.env_var),
            "suite `{}` references untracked env var `{}`",
            suite.name,
            suite.env_var
        );
        for pair in [
            ["--locked", "--no-tests"],
            ["--no-tests", "fail"],
            ["--test-threads", "1"],
            ["--run-ignored", "only"],
        ] {
            assert!(
                suite.args.windows(2).any(|window| window == pair),
                "suite `{}` must include {:?}: {:?}",
                suite.name,
                pair,
                suite.args
            );
        }
    }
    assert!(all_suite_names().contains(&ROLE_SPLIT_SUITE));
}

#[test]
fn resolve_env_fails_loud_when_any_required_variable_is_missing_or_invalid() {
    let empty = BTreeMap::new();
    let err = resolve_env(None, &empty).unwrap_err().to_string();
    for key in REQUIRED_ENV_VARS {
        assert!(err.contains(key), "error must name {key}: {err}");
    }

    let partial = BTreeMap::from([(
        "KXED_TEST_TASK_REDIS_URL".to_owned(),
        "redis://127.0.0.1:6379/0".to_owned(),
    )]);
    let err = resolve_env(None, &partial).unwrap_err().to_string();
    assert!(!err.contains("KXED_TEST_TASK_REDIS_URL"), "{err}");
    assert!(err.contains("KXED_TEST_CACHE_REDIS_URL"), "{err}");
    assert!(err.contains("KXED_TEST_REDIS_URL"), "{err}");

    let bad_scheme = BTreeMap::from([
        (
            "KXED_TEST_TASK_REDIS_URL".to_owned(),
            "http://127.0.0.1:6379".to_owned(),
        ),
        (
            "KXED_TEST_CACHE_REDIS_URL".to_owned(),
            "redis://127.0.0.1:6379/0".to_owned(),
        ),
        (
            "KXED_TEST_REDIS_URL".to_owned(),
            "redis://127.0.0.1:6379/0".to_owned(),
        ),
    ]);
    assert!(resolve_env(None, &bad_scheme).is_err());

    let overridden = resolve_env(Some("redis://127.0.0.1:26379/0"), &empty).unwrap();
    for key in REQUIRED_ENV_VARS {
        assert_eq!(overridden[key], "redis://127.0.0.1:26379/0");
    }
    assert_eq!(
        overridden["KXED_TEST_SESSION_REDIS_URL"],
        "redis://127.0.0.1:26379/0"
    );
}

#[test]
fn validate_redis_url_parses_schemes_auth_ports_and_ipv6() {
    assert_eq!(
        validate_redis_url("test", "redis://127.0.0.1:6379/0").unwrap(),
        Endpoint {
            tls: false,
            has_auth: false,
            host: "127.0.0.1".into(),
            port: 6379,
        }
    );
    assert_eq!(
        validate_redis_url("test", "valkey://:secret@127.0.0.1:25381/0?timeout=1").unwrap(),
        Endpoint {
            tls: false,
            has_auth: true,
            host: "127.0.0.1".into(),
            port: 25381,
        }
    );
    assert_eq!(
        validate_redis_url("test", "rediss://[::1]:6380/2").unwrap(),
        Endpoint {
            tls: true,
            has_auth: false,
            host: "::1".into(),
            port: 6380,
        }
    );
    assert_eq!(
        validate_redis_url("test", "valkeys://localhost").unwrap(),
        Endpoint {
            tls: true,
            has_auth: false,
            host: "localhost".into(),
            port: 6379,
        }
    );
    for invalid in [
        "",
        "postgres://127.0.0.1:5432/db",
        "redis:///0",
        "redis://127.0.0.1:abc",
    ] {
        assert!(validate_redis_url("test", invalid).is_err(), "{invalid}");
    }
}

#[test]
fn options_parser_validates_flags_and_suite_names() {
    assert_eq!(
        Options::parse(
            ["--url", "redis://127.0.0.1:6379/0", "--only", "cache-redis"].map(str::to_owned)
        )
        .unwrap(),
        Options {
            url: Some("redis://127.0.0.1:6379/0".into()),
            only: Some("cache-redis".into()),
            list: false,
        }
    );
    assert!(Options::parse(["--only", ROLE_SPLIT_SUITE].map(str::to_owned)).is_ok());
    for bad in [
        &["--only", "nonexistent"][..],
        &["--list", "--only", "cache-redis"][..],
        &["--url"][..],
        &["--unknown"][..],
    ] {
        assert!(
            Options::parse(bad.iter().map(|value| (*value).to_owned())).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn role_split_target_detection_handles_file_and_directory_layouts() {
    let temp = tempfile::tempdir().unwrap();
    assert!(!role_split_target_exists(temp.path()));

    let single = temp
        .path()
        .join("crates/kxed/tests/role_split_processes.rs");
    fs::create_dir_all(single.parent().unwrap()).unwrap();
    fs::write(&single, "").unwrap();
    assert!(role_split_target_exists(temp.path()));
    fs::remove_file(&single).unwrap();

    let dir_main = temp
        .path()
        .join("crates/kxed/tests/role_split_processes/main.rs");
    fs::create_dir_all(dir_main.parent().unwrap()).unwrap();
    fs::write(&dir_main, "").unwrap();
    assert!(role_split_target_exists(temp.path()));
}

#[test]
fn nextest_oneline_list_parser_detects_matched_and_empty_outputs() {
    assert!(!has_listed_tests(""));
    assert!(!has_listed_tests("\n   \n\t\n"));
    assert!(has_listed_tests(
        "kxed::role_split_processes redis_web_and_worker_share_task_store\n"
    ));
    assert!(has_listed_tests(
        "kxed::role_split_processes redis_a\nkxed::role_split_processes redis_b\n"
    ));
}

#[test]
fn connect_any_falls_back_from_unreachable_address_to_live_listener() {
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = closed.local_addr().unwrap();
    drop(closed);

    let live = TcpListener::bind("127.0.0.1:0").unwrap();
    let live_addr = live.local_addr().unwrap();

    let stream = connect_any(&[closed_addr, live_addr], Duration::from_secs(2))
        .expect("should fall back to the reachable address");
    assert_eq!(stream.peer_addr().unwrap(), live_addr);
    assert!(connect_any(&[closed_addr], Duration::from_secs(1)).is_err());
    assert!(connect_any(&[], Duration::from_secs(1)).is_err());
}

#[test]
fn ci_redis_commands_reference_real_workspace_packages_features_and_targets() {
    let root = support::workspace_root();
    let output = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut packages: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>, bool)> =
        BTreeMap::new();
    for package in metadata["packages"].as_array().unwrap() {
        let name = package["name"].as_str().unwrap().to_owned();
        let features = package["features"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(feature, _)| feature.clone())
            .collect();
        let mut tests = BTreeSet::new();
        let mut has_lib = false;
        for target in package["targets"].as_array().into_iter().flatten() {
            let target_name = target["name"].as_str().unwrap().to_owned();
            for kind in target["kind"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                match kind {
                    "test" => {
                        tests.insert(target_name.clone());
                    }
                    "lib" | "rlib" | "proc-macro" => has_lib = true,
                    _ => {}
                }
            }
        }
        packages.insert(name, (features, tests, has_lib));
    }

    for suite in REQUIRED_SUITES {
        let mut pkg = None;
        let mut features = Vec::new();
        let mut targets = Vec::new();
        let mut wants_lib = false;
        let mut index = 0;
        while index < suite.args.len() {
            match suite.args[index] {
                "-p" => {
                    pkg = suite.args.get(index + 1).copied();
                    index += 2;
                }
                "--features" => {
                    if let Some(list) = suite.args.get(index + 1) {
                        features.extend(list.split(',').filter(|item| !item.is_empty()));
                    }
                    index += 2;
                }
                "--test" => {
                    if let Some(target) = suite.args.get(index + 1) {
                        targets.push(*target);
                    }
                    index += 2;
                }
                "--lib" => {
                    wants_lib = true;
                    index += 1;
                }
                _ => index += 1,
            }
        }
        let pkg = pkg.unwrap_or_else(|| panic!("suite `{}` missing -p", suite.name));
        let (known_features, known_tests, has_lib) = packages
            .get(pkg)
            .unwrap_or_else(|| panic!("suite `{}` references unknown package `{pkg}`", suite.name));
        if wants_lib {
            assert!(*has_lib, "package `{pkg}` has no lib target");
        }
        for feature in features {
            assert!(
                known_features.contains(feature),
                "suite `{}`: package `{pkg}` has no feature `{feature}`",
                suite.name
            );
        }
        for target in targets {
            assert!(
                known_tests.contains(target),
                "suite `{}`: package `{pkg}` has no test target `{target}`",
                suite.name
            );
        }
    }
}

#[test]
fn github_workflows_wire_valkey_service_and_ci_redis_job() {
    let root = support::workspace_root();
    for file in [".github/workflows/ci.yml", ".github/workflows/ci-fast.yml"] {
        let content = fs::read_to_string(root.join(file)).unwrap();
        for needle in [
            "test-redis-multiprocess:",
            "valkey/valkey:8-alpine",
            "--health-cmd=\"valkey-cli ping\"",
            "KXED_TEST_TASK_REDIS_URL: redis://127.0.0.1:6379/0",
            "KXED_TEST_CACHE_REDIS_URL: redis://127.0.0.1:6379/0",
            "KXED_TEST_REDIS_URL: redis://127.0.0.1:6379/0",
            "cargo xtask ci-redis",
        ] {
            assert!(content.contains(needle), "{file} must contain `{needle}`");
        }
    }
    let ci_fast = fs::read_to_string(root.join(".github/workflows/ci-fast.yml")).unwrap();
    for needle in [
        "RESULT_TEST_REDIS_MULTIPROCESS: ${{ needs.test-redis-multiprocess.result }}",
        "\"test-redis-multiprocess:RESULT_TEST_REDIS_MULTIPROCESS\"",
    ] {
        assert!(
            ci_fast.contains(needle),
            "ci-fast.yml ci-summary must require test-redis-multiprocess (`{needle}`)"
        );
    }
}
