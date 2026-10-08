use super::commits::{candidates, check, resolve, skipped, Reach};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=kxed",
            "-c",
            "user.email=kxed@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn commit(root: &Path, message: &str) -> String {
    git(root, &["commit", "--quiet", "--allow-empty", "-m", message]);
    git(root, &["rev-parse", "--short=8", "HEAD"])
}

#[test]
fn only_backticked_mixed_hex_counts_as_a_hash() {
    let source = "提交 `0123abcd` 与 `fedc9876543`；字节数 `67108864`，大写 `0123ABCD`，单词 `facade`，过短 `ab12`，外部仓库 `2835f19ded08f5171a8316880df01aa943fb0968`，正文 0123abce。\n\n```text\n`9876fedc`\n```\n";
    let found: Vec<String> = candidates(source)
        .into_iter()
        .map(|(_, hash)| hash)
        .collect();
    assert_eq!(found, ["0123abcd", "fedc9876543"]);
    assert!(skipped(
        "docs/verification/2026-10-06-d841b260-perf-local.md"
    ));
    assert!(!skipped("docs/KNOWN-ISSUES.md"));
}

#[test]
fn hashes_must_be_commits_that_head_contains() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git(root, &["init", "--quiet", "--initial-branch=main"]);
    let base = commit(root, "base");
    git(root, &["checkout", "--quiet", "-b", "side"]);
    let rebased_away = commit(root, "side");
    git(root, &["checkout", "--quiet", "main"]);
    let head = commit(root, "main");
    let missing = "0123abcd".to_owned();
    let hashes = BTreeSet::from([
        base.clone(),
        rebased_away.clone(),
        head.clone(),
        missing.clone(),
    ]);
    let reach = resolve(root, &hashes).unwrap();
    let expected = BTreeMap::from([
        (base.clone(), Reach::Ancestor),
        (rebased_away.clone(), Reach::Unreachable),
        (head.clone(), Reach::Ancestor),
        (missing.clone(), Reach::NotCommit),
    ]);
    assert_eq!(reach, expected);
    let found: Vec<(String, usize, String)> = [base, rebased_away.clone(), head, missing.clone()]
        .into_iter()
        .map(|hash| ("docs/BENCH.md".to_owned(), 3, hash))
        .collect();
    let failures = check(&found, &reach);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].starts_with(&format!(
        "docs/BENCH.md:3: `{rebased_away}` is a commit that HEAD does not contain"
    )));
    assert!(failures[1].starts_with(&format!(
        "docs/BENCH.md:3: `{missing}` looks like a commit hash"
    )));
    assert!(resolve(root, &BTreeSet::new()).unwrap().is_empty());
}
