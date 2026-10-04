use super::steps::{Action, Step};
use super::{invoke_concurrently, parts, plan, position, preflight, steps};
use std::sync::atomic::{AtomicBool, Ordering};

fn names(args: &[&str]) -> Vec<String> {
    let all = steps::all();
    let owned: Vec<String> = args.iter().map(|value| (*value).to_string()).collect();
    plan(&all, &owned)
        .expect("plan is valid")
        .into_iter()
        .map(|step| step.name.to_string())
        .collect()
}

fn group(name: &str) -> Vec<&'static str> {
    let all = steps::all();
    let step = all
        .iter()
        .find(|step| step.name == name)
        .unwrap_or_else(|| panic!("gate is missing {name}"));
    parts(step).iter().map(|part| part.name).collect()
}

#[test]
fn every_step_name_is_unique_so_from_and_only_resolve_to_one_step() {
    let all = steps::all();
    let mut seen = std::collections::BTreeSet::new();
    for step in all.iter().chain(all.iter().flat_map(parts)) {
        assert!(seen.insert(step.name), "duplicate gate step: {}", step.name);
    }
}

#[test]
fn the_default_plan_runs_every_step_in_the_declared_order() {
    let all = steps::all();
    let expected: Vec<String> = all.iter().map(|step| step.name.to_string()).collect();
    assert_eq!(names(&[]), expected);
}

#[test]
fn from_resumes_at_the_named_step_and_keeps_the_tail() {
    let selected = names(&["--from", "examples-and-guides"]);
    assert_eq!(
        selected.first().map(String::as_str),
        Some("examples-and-guides")
    );
    assert_eq!(
        selected.last().map(String::as_str),
        Some("browser-regression")
    );
    assert!(!selected.contains(&"clippy".to_string()));
}

#[test]
fn from_a_grouped_step_resumes_at_its_concurrent_group() {
    let selected = names(&["--from", "task-cluster-smoke"]);
    assert_eq!(
        selected,
        vec![
            "cluster-smokes".to_string(),
            "browser-regression".to_string()
        ]
    );
}

#[test]
fn only_selects_one_part_of_a_concurrent_group_or_the_whole_group() {
    assert_eq!(
        names(&["--only", "task-cluster-smoke"]),
        vec!["task-cluster-smoke"]
    );
    assert_eq!(names(&["--only", "guide-check"]), vec!["guide-check"]);
    assert_eq!(names(&["--only", "cluster-smokes"]), vec!["cluster-smokes"]);
}

static SECOND_PART_RAN: AtomicBool = AtomicBool::new(false);

#[test]
fn a_concurrent_group_runs_every_part_and_reports_every_failure() {
    let members = [
        Step {
            name: "first",
            action: Action::InProcess(|| anyhow::bail!("first broke")),
        },
        Step {
            name: "second",
            action: Action::InProcess(|| {
                SECOND_PART_RAN.store(true, Ordering::SeqCst);
                Ok(())
            }),
        },
        Step {
            name: "third",
            action: Action::InProcess(|| anyhow::bail!("third broke")),
        },
    ];
    let error = invoke_concurrently(&members).unwrap_err().to_string();
    assert!(error.contains("first: first broke"), "{error}");
    assert!(error.contains("third: third broke"), "{error}");
    assert!(SECOND_PART_RAN.load(Ordering::SeqCst));
}

#[test]
fn the_test_build_step_compiles_right_before_the_test_run() {
    let selected = names(&[]);
    let index = |name: &str| selected.iter().position(|step| step == name).unwrap();
    assert_eq!(index("test-build") + 1, index("test"));
}

#[test]
fn the_advisory_step_is_gated_and_rejects_an_active_lock_only_path() {
    assert_eq!(names(&["--only", "advisory"]), vec!["advisory"]);
    let unreachable =
        super::advisory::require_unreachable(true, "", "warning: nothing to print.\n");
    assert!(unreachable.is_ok());
    let active = "rkyv v0.7.46\n`-- sqlx-postgres v0.8.6\n";
    let error = super::advisory::require_unreachable(true, active, "").unwrap_err();
    assert!(
        error.to_string().contains("active dependency path"),
        "{error}"
    );
}

#[test]
fn the_advisory_step_fails_when_cargo_tree_cannot_prove_the_package_lock_only() {
    let gone = "error: package ID specification `rkyv@0.7.46` did not match any packages\n";
    let error = super::advisory::require_unreachable(false, "", gone).unwrap_err();
    assert!(error.to_string().contains("must be removed"), "{error}");
    let broken = "error: failed to download `rkyv v0.7.46`\n";
    let error = super::advisory::require_unreachable(false, "", broken).unwrap_err();
    assert!(error.to_string().contains("could not prove"), "{error}");
}

#[test]
fn the_advisory_reachability_probe_refuses_to_rewrite_a_stale_lockfile() {
    for manifest in [None, Some("fuzz/Cargo.toml")] {
        let tree = super::advisory::tree_command(manifest);
        let args: Vec<_> = tree.get_args().collect();
        assert_eq!(tree.get_program(), "cargo");
        assert_eq!(args.first().copied(), Some(std::ffi::OsStr::new("tree")));
        assert!(args.contains(&std::ffi::OsStr::new("--locked")), "{args:?}");
    }
}

#[test]
fn the_fuzz_lock_is_audited_without_the_ignore_unless_it_holds_the_lock_only_package() {
    let gone = "error: package ID specification `rkyv@0.7.46` did not match any packages\n";
    assert!(!super::advisory::fuzz_lock_needs_ignore(false, "", gone).unwrap());
    assert!(super::advisory::fuzz_lock_needs_ignore(true, "", "").unwrap());
    let active = "rkyv v0.7.46\n`-- kxed-fuzz v0.0.0\n";
    assert!(super::advisory::fuzz_lock_needs_ignore(true, active, "").is_err());
}

#[test]
fn fuzz_check_runs_right_after_advisory() {
    let selected = names(&[]);
    let index = |name: &str| selected.iter().position(|step| step == name).unwrap();
    assert_eq!(index("advisory") + 1, index("fuzz-check"));
    assert_eq!(names(&["--only", "fuzz-check"]), vec!["fuzz-check"]);
}

#[test]
fn an_unknown_step_name_fails_instead_of_silently_running_everything() {
    let all = steps::all();
    assert!(position(&all, "no-such-step").is_err());
    let args = vec!["--from".to_string(), "no-such-step".to_string()];
    assert!(plan(&all, &args).is_err());
}

#[test]
fn an_unknown_option_fails_instead_of_being_ignored() {
    let all = steps::all();
    let args = vec!["--fast".to_string()];
    assert!(plan(&all, &args).is_err());
}

#[test]
fn from_without_a_name_fails_instead_of_defaulting() {
    let all = steps::all();
    let args = vec!["--from".to_string()];
    assert!(plan(&all, &args).is_err());
}

/// `--all-targets` 不编译 doctest，README 作为 crate rustdoc 的示例只能靠独立的 `--doc` 步骤覆盖。
#[test]
fn the_doctest_step_runs_inside_the_all_features_block() {
    let selected = names(&[]);
    let index = |name: &str| {
        selected
            .iter()
            .position(|step| step == name)
            .unwrap_or_else(|| panic!("gate is missing {name}"))
    };
    assert_eq!(index("doctest"), index("test") + 1);
}

/// 真实 workspace 里 resident 的 README 带 Rust 示例，选择逻辑漏掉它就等于 doctest 步骤空跑。
#[test]
fn the_doctest_step_selects_the_resident_readme_example() {
    let root = crate::support::workspace_root();
    let metadata = crate::support::cargo_metadata(&root).unwrap();
    let selected = super::doctest::documented_packages(&metadata).unwrap();
    assert!(
        selected.iter().any(|name| name == "kxed-resident"),
        "{selected:?}"
    );
}

#[test]
fn the_guide_check_runs_alongside_the_example_check() {
    assert_eq!(
        group("examples-and-guides"),
        vec!["examples", "guide-check"]
    );
}

/// smoke 用 default features 构建 example，必须留在 default features 连续段内；
/// 插进 all-features 步骤之间会让两套 fingerprint 互相失效缓存。bundle 会重写
/// `assets/`，smoke-build 排在它之后才不会构建两遍内嵌 assets 的 example。
#[test]
fn the_smokes_build_after_the_bundle_and_stay_inside_the_default_features_block() {
    let selected = names(&[]);
    let index = |name: &str| {
        selected
            .iter()
            .position(|step| step == name)
            .unwrap_or_else(|| panic!("gate is missing {name}"))
    };
    assert!(index("doctest") < index("examples-and-guides"));
    assert!(index("browser-assets-clean") < index("smoke-build"));
    assert_eq!(index("smoke-build") + 1, index("cluster-smokes"));
    assert!(index("cluster-smokes") < index("browser-regression"));
    assert_eq!(
        group("cluster-smokes"),
        vec![
            "default-process-smoke",
            "livecell-cluster-smoke",
            "task-cluster-smoke"
        ]
    );
}

#[test]
fn release_checks_stay_out_of_the_daily_gate() {
    let gate: Vec<&str> = steps::all().iter().map(|step| step.name).collect();
    let release: Vec<&str> = steps::release().iter().map(|step| step.name).collect();
    assert!(release.iter().all(|name| !gate.contains(name)), "{gate:?}");
}

#[test]
fn rustdoc_lint_and_license_checks_run_only_in_release() {
    let release: Vec<&str> = steps::release().iter().map(|step| step.name).collect();
    assert_eq!(
        release,
        vec!["package", "license", "rustdoc", "compose", "deploy-static"]
    );
    let rustdoc = steps::release()
        .into_iter()
        .find(|step| step.name == "rustdoc")
        .unwrap();
    let Action::Spawn { args, env, .. } = rustdoc.action else {
        panic!("rustdoc must spawn cargo doc");
    };
    assert_eq!(args.first().copied(), Some("doc"));
    assert!(args.contains(&"--locked") && args.contains(&"--all-features"));
    assert!(env.contains(&("RUSTDOCFLAGS", "-D warnings")), "{env:?}");
    assert!(env.contains(&("CARGO_TARGET_DIR", "target/all-features")));
}

#[test]
fn docs_check_runs_after_code_shape_and_before_clippy() {
    let selected = names(&[]);
    let index = |name: &str| selected.iter().position(|step| step == name).unwrap();
    assert_eq!(index("code-shape") + 1, index("docs-check"));
    assert!(index("docs-check") < index("clippy"));
    assert_eq!(names(&["--only", "docs-check"]), vec!["docs-check"]);
}

#[test]
fn only_variables_with_the_test_service_prefix_are_cleared() {
    use std::ffi::OsString;
    let vars = [
        ("KXED_TEST_TASK_DATABASE_URL", "postgres://pg"),
        ("KXED_TEST_SEARCH_DATABASE_URL", "x"),
        ("KXED_ENV", "production"),
        ("PATH", "/bin"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    assert_eq!(
        preflight::test_service_vars(vars),
        vec![
            OsString::from("KXED_TEST_SEARCH_DATABASE_URL"),
            OsString::from("KXED_TEST_TASK_DATABASE_URL")
        ]
    );
    assert!(preflight::test_service_vars(Vec::new()).is_empty());
}

#[test]
fn smoke_ports_are_checked_only_when_the_plan_runs_a_cluster_smoke() {
    let all = steps::all();
    let needs = |args: &[&str]| {
        let owned: Vec<String> = args.iter().map(|value| (*value).to_string()).collect();
        preflight::needs_smoke_ports(&plan(&all, &owned).unwrap())
    };
    assert!(needs(&[]));
    assert!(needs(&["--only", "task-cluster-smoke"]));
    assert!(needs(&["--only", "cluster-smokes"]));
    assert!(!needs(&["--only", "fmt"]));
    assert!(!needs(&["--from", "browser-regression"]));
}
