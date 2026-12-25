use super::{all, gates, lint, select_group};
use crate::doctor::{Purpose, TOOLS, needed};
use crate::gate::{plan, steps::Step};
use crate::support;

#[cfg(unix)]
mod compile_push;
#[cfg(unix)]
mod pre_commit;
#[cfg(unix)]
mod pre_push;
#[cfg(unix)]
mod repo;

fn step_names(steps: &[Step]) -> Vec<&'static str> {
    steps.iter().map(|step| step.name).collect()
}

#[test]
fn ci_fast_combines_gates_and_lint_without_full_test_suites() {
    let gate_names = step_names(&gates());
    let lint_names = step_names(&lint());
    let all_names = step_names(&all());
    assert_eq!(
        gate_names,
        vec![
            "fmt",
            "xtask-test",
            "code-shape",
            "manifest-check",
            "docs-check",
            "procedure-integration"
        ]
    );
    assert_eq!(
        lint_names,
        vec!["clippy", "clippy-default", "clippy-backends"]
    );
    let mut expected = gate_names;
    expected.extend(lint_names);
    assert_eq!(all_names, expected);
    for forbidden in [
        "test-build",
        "test",
        "doctest",
        "browser-regression",
        "package",
    ] {
        assert!(!all_names.contains(&forbidden), "{all_names:?}");
    }
}

#[test]
fn ci_fast_group_option_selects_gates_or_lint_and_rejects_invalid_values() {
    let (gate_steps, rest) = select_group(vec!["--group".into(), "gates".into()]).unwrap();
    assert_eq!(step_names(&gate_steps), step_names(&gates()));
    assert!(rest.is_empty());

    let (lint_steps, rest) = select_group(vec![
        "--group".into(),
        "lint".into(),
        "--only".into(),
        "clippy-default".into(),
    ])
    .unwrap();
    let selected = plan(&lint_steps, &rest).unwrap();
    assert_eq!(
        selected.iter().map(|step| step.name).collect::<Vec<_>>(),
        vec!["clippy-default"]
    );

    assert!(select_group(vec!["--group".into()]).is_err());
    assert!(select_group(vec!["--group".into(), "unknown".into()]).is_err());
    assert!(
        select_group(vec![
            "--group".into(),
            "gates".into(),
            "--group".into(),
            "lint".into()
        ])
        .is_err()
    );
}

#[test]
fn ci_fast_doctor_checks_nextest_only_when_procedure_integration_runs() {
    let nextest = TOOLS
        .iter()
        .find(|tool| tool.name == "cargo-nextest")
        .unwrap();
    let names = step_names(&all());
    for mask in 0..1 << names.len() {
        let selected: Vec<_> = names
            .iter()
            .enumerate()
            .filter_map(|(index, &name)| (mask & 1 << index != 0).then_some(name))
            .collect();
        assert_eq!(
            needed(nextest, Purpose::Gate, Some(&selected)),
            selected.contains(&"procedure-integration"),
            "{selected:?}"
        );
    }
}

#[test]
fn ci_workflows_delegate_to_ci_fast() {
    let root = support::workspace_root();
    let ci_fast = std::fs::read_to_string(root.join(".github/workflows/ci-fast.yml")).unwrap();
    for needle in [
        "cargo xtask ci-fast --group gates",
        "cargo xtask ci-fast --only clippy",
        "cargo xtask ci-fast --only clippy-default",
        "cargo xtask ci-fast --only clippy-backends",
    ] {
        assert!(
            ci_fast.contains(needle),
            "ci-fast.yml must delegate to `{needle}`"
        );
    }

    let ci = std::fs::read_to_string(root.join(".github/workflows/ci.yml")).unwrap();
    for needle in [
        "cargo xtask ci-fast --group gates",
        "cargo xtask ci-fast --group lint",
    ] {
        assert!(ci.contains(needle), "ci.yml must delegate to `{needle}`");
    }
}

#[test]
fn git_repo_env_scrubbing_filters_hook_location_vars_only() {
    let found = crate::gate::preflight::git_repo_vars([
        ("GIT_DIR".into(), "/repo/.git/worktrees/wt".into()),
        ("GIT_INDEX_FILE".into(), "/repo/.git/index".into()),
        ("GIT_WORK_TREE".into(), "/repo".into()),
        ("GIT_AUTHOR_NAME".into(), "tester".into()),
        ("PATH".into(), "/usr/bin".into()),
    ]);
    assert_eq!(
        found,
        vec![
            std::ffi::OsString::from("GIT_DIR"),
            std::ffi::OsString::from("GIT_INDEX_FILE"),
            std::ffi::OsString::from("GIT_WORK_TREE"),
        ]
    );
}
