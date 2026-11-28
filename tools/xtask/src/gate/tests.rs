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
fn default_features_clippy_runs_right_after_the_all_features_clippy() {
    let selected = names(&[]);
    let index = |name: &str| selected.iter().position(|step| step == name).unwrap();
    assert_eq!(index("clippy") + 1, index("clippy-default"));
    let step = steps::all()
        .into_iter()
        .find(|step| step.name == "clippy-default")
        .unwrap();
    let Action::Spawn { args, .. } = step.action else {
        panic!("clippy-default must spawn cargo clippy");
    };
    assert_eq!(args.first().copied(), Some("clippy"));
    assert!(args.contains(&"--all-targets") && !args.contains(&"--all-features"));
}

#[test]
fn fuzz_and_desktop_checks_run_right_after_advisory() {
    let selected = names(&[]);
    let index = |name: &str| selected.iter().position(|step| step == name).unwrap();
    assert_eq!(index("advisory") + 1, index("fuzz-check"));
    assert_eq!(index("fuzz-check") + 1, index("desktop-check"));
    assert_eq!(index("desktop-check") + 1, index("windows-check"));
    assert_eq!(index("windows-check") + 1, index("loom"));
    assert!(index("loom") < index("clippy"));
    assert_eq!(names(&["--only", "advisory"]), vec!["advisory"]);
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
        vec![
            "package",
            "license",
            "rustdoc",
            "compose",
            "deploy-static",
            "deploy-template",
            "k8s-runtime",
            "perf-smoke"
        ]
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
}

#[test]
fn every_feature_set_builds_into_the_default_target_directory() {
    fn check(step: &Step) {
        match &step.action {
            Action::Spawn { env, .. } => assert!(
                env.iter().all(|(name, _)| *name != "CARGO_TARGET_DIR"),
                "{}: {env:?}",
                step.name
            ),
            Action::Concurrent(parts) => parts.iter().for_each(check),
            Action::InProcess(_) => {}
        }
    }
    steps::all().iter().chain(&steps::release()).for_each(check);
}

#[test]
fn manifest_and_docs_checks_run_after_code_shape_and_before_clippy() {
    let selected = names(&[]);
    let index = |name: &str| selected.iter().position(|step| step == name).unwrap();
    assert_eq!(index("code-shape") + 1, index("manifest-check"));
    assert_eq!(index("manifest-check") + 1, index("docs-check"));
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

#[test]
fn a_recorded_run_stops_at_the_first_failure_and_marks_the_rest_unknown() {
    use crate::support::evidence::Verdict;
    let step = |name| Step {
        name,
        action: Action::InProcess(|| Ok(())),
    };
    let steps = [step("first"), step("broken"), step("after")];
    let plan: Vec<&Step> = steps.iter().collect();
    let ran = std::sync::Mutex::new(Vec::new());
    let records = super::execute_recorded("gate", &plan, |step| {
        ran.lock().unwrap().push(step.name);
        if step.name == "broken" {
            anyhow::bail!("exit status 101");
        }
        Ok(())
    });
    assert_eq!(*ran.lock().unwrap(), ["first", "broken"]);
    let verdicts: Vec<_> = records
        .iter()
        .map(|record| (record.name.as_str(), record.verdict))
        .collect();
    assert_eq!(
        verdicts,
        [
            ("first", Verdict::Pass),
            ("broken", Verdict::Fail),
            ("after", Verdict::Unknown)
        ]
    );
    assert_eq!(records[1].detail, "exit status 101");
    assert_eq!(records[2].detail, "not run after broken failed");
    assert_eq!(records[2].command, "cargo xtask gate --only after");
}
