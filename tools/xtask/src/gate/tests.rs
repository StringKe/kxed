use super::{plan, position, steps};

fn names(args: &[&str]) -> Vec<String> {
    let all = steps::all();
    let owned: Vec<String> = args.iter().map(|value| (*value).to_string()).collect();
    plan(&all, &owned)
        .expect("plan is valid")
        .into_iter()
        .map(|step| step.name.to_string())
        .collect()
}

#[test]
fn every_step_name_is_unique_so_from_and_only_resolve_to_one_step() {
    let all = steps::all();
    let mut seen = std::collections::BTreeSet::new();
    for step in &all {
        assert!(seen.insert(step.name), "duplicate gate step: {}", step.name);
    }
    assert_eq!(seen.len(), all.len());
}

#[test]
fn the_default_plan_runs_every_step_in_the_declared_order() {
    let all = steps::all();
    let expected: Vec<String> = all.iter().map(|step| step.name.to_string()).collect();
    assert_eq!(names(&[]), expected);
}

#[test]
fn from_resumes_at_the_named_step_and_keeps_the_tail() {
    let selected = names(&["--from", "examples"]);
    assert_eq!(selected.first().map(String::as_str), Some("examples"));
    assert_eq!(
        selected.last().map(String::as_str),
        Some("browser-regression")
    );
    assert!(!selected.contains(&"clippy".to_string()));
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
    let tree = super::advisory::tree_command();
    let args: Vec<_> = tree.get_args().collect();
    assert_eq!(tree.get_program(), "cargo");
    assert_eq!(args.first().copied(), Some(std::ffi::OsStr::new("tree")));
    assert!(args.contains(&std::ffi::OsStr::new("--locked")), "{args:?}");
}

#[test]
fn only_runs_exactly_one_step() {
    assert_eq!(names(&["--only", "code-shape"]), vec!["code-shape"]);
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
fn the_guide_check_step_follows_the_example_check() {
    let selected = names(&[]);
    let index = |name: &str| selected.iter().position(|step| step == name).unwrap();
    assert_eq!(index("guide-check"), index("examples") + 1);
}

/// Task 多进程 smoke 用 default features 构建 example，必须留在 default features
/// 连续段内；插进 all-features 步骤之间会让两套 fingerprint 互相失效缓存。
#[test]
fn the_task_cluster_smoke_stays_inside_the_default_features_block() {
    let selected = names(&[]);
    let index = |name: &str| {
        selected
            .iter()
            .position(|step| step == name)
            .unwrap_or_else(|| panic!("gate is missing {name}"))
    };
    let examples = index("examples");
    let task = index("task-cluster-smoke");
    let browser = index("browser-regression");
    assert!(examples < task);
    assert!(task < browser);
}

#[test]
fn release_checks_stay_out_of_the_daily_gate() {
    let gate: Vec<&str> = steps::all().iter().map(|step| step.name).collect();
    let release: Vec<&str> = steps::release().iter().map(|step| step.name).collect();
    assert!(release.iter().all(|name| !gate.contains(name)), "{gate:?}");
}
