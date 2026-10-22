use super::upgrading_history::{code_commits, parse_log, unlisted, Change, Hunk};
use super::upgrading_trace::{breaks, gains};

const HEAD: &str = "# 升级\n\n## a\n\n引入提交：`11111111`（2026-10-01）\n\n| 改前 | 改后 |\n|---|---|\n| x | y |\n| z | w |\n\n## b\n\n引入提交：Unreleased\n\n| 改前 | 改后 |\n|---|---|\n| p | q |\n| r | s |\n```text\n| 不是表格 |\n```\n";

fn change(commit: &str, start: usize, added: usize, removed: &[&str]) -> Change {
    Change {
        commit: commit.to_owned(),
        date: "2026-10-21".to_owned(),
        code: true,
        hunks: vec![Hunk {
            start,
            added,
            removed: removed.iter().map(|line| (*line).to_owned()).collect(),
        }],
    }
}

fn failures(source: &str, changes: &[Change]) -> Vec<String> {
    unlisted(source, &gains(HEAD, changes))
}

#[test]
fn a_commit_that_adds_rows_must_be_listed_in_the_section() {
    let changes = [change("2222222222", 10, 1, &[])];
    assert_eq!(
        failures(HEAD, &changes),
        ["docs/UPGRADING.md:5: section `a` gained table rows in commit `22222222`, which its 引入提交： paragraph does not list; append `22222222`（2026-10-21）"]
    );
    let listed = HEAD.replace(
        "引入提交：`11111111`（2026-10-01）",
        "引入提交：`11111111`（2026-10-01）、`22222222`（2026-10-21）",
    );
    assert!(failures(&listed, &changes).is_empty());
}

#[test]
fn a_docs_only_commit_that_adds_rows_is_not_an_introduction() {
    let mut changes = [change("2222222222", 10, 1, &[])];
    changes[0].code = false;
    assert!(gains(HEAD, &changes).is_empty());
    assert!(failures(HEAD, &changes).is_empty());
}

#[test]
fn only_commits_touching_files_outside_docs_and_changelog_count_as_code() {
    let log = "\u{1}aaaaaaaaaa\n\ndocs/UPGRADING.md\nCHANGELOG.md\ndocs/en/guide/16-database.md\n\u{1}bbbbbbbbbb\n\ndocs/UPGRADING.md\nplugins/auth/src/metrics.rs\n\u{1}cccccccccc\n\nCHANGELOG.md\ndocs/UPGRADING.md\ntools/xtask/src/main.rs\n";
    let code: Vec<String> = code_commits(log).into_iter().collect();
    assert_eq!(code, ["bbbbbbbbbb", "cccccccccc"]);
}

#[test]
fn rows_gained_under_an_old_title_are_reported_under_the_renamed_section() {
    let renamed = change("3333333333", 3, 1, &["## old-a"]);
    let changes = [renamed, change("2222222222", 10, 1, &[])];
    assert_eq!(
        failures(HEAD, &changes),
        ["docs/UPGRADING.md:5: section `a` gained table rows in commit `22222222`, which its 引入提交： paragraph does not list; append `22222222`（2026-10-21）"]
    );
    let listed = HEAD.replace(
        "引入提交：`11111111`（2026-10-01）",
        "引入提交：`11111111`（2026-10-01）、`22222222`（2026-10-21）",
    );
    assert!(failures(&listed, &changes).is_empty());
}

#[test]
fn a_gain_whose_section_is_missing_from_the_source_is_reported() {
    let gained = [(
        "gone".to_owned(),
        "4444444444".to_owned(),
        "2026-10-21".to_owned(),
    )];
    let found = unlisted(HEAD, &gained);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0]
        .starts_with("docs/UPGRADING.md: section `gone` gained table rows in commit `44444444`"));
}

#[test]
fn rewording_a_row_or_editing_a_fenced_block_adds_no_row() {
    let reworded = [change("2222222222", 9, 1, &["| x | old |"])];
    assert!(gains(HEAD, &reworded).is_empty());
    let fenced = [change("3333333333", 21, 1, &[])];
    assert!(gains(HEAD, &fenced).is_empty());
}

#[test]
fn unreleased_stands_for_the_commits_newer_than_the_newest_listed_one() {
    let changes = [
        change("6666666666", 19, 1, &[]),
        change("5555555555", 18, 1, &[]),
        change("4444444444", 16, 1, &[]),
    ];
    assert!(failures(HEAD, &changes).is_empty());
    let backfilled = HEAD.replace(
        "引入提交：Unreleased",
        "引入提交：`55555555`（2026-10-21）、Unreleased",
    );
    let found = failures(&backfilled, &changes);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0]
        .starts_with("docs/UPGRADING.md:14: section `b` gained table rows in commit `44444444`"));
}

#[test]
fn hunk_bodies_are_read_by_their_line_counts() {
    let log = "\u{1}abcdef0123 2026-10-21\n\ndiff --git a/docs/UPGRADING.md b/docs/UPGRADING.md\n--- a/docs/UPGRADING.md\n+++ b/docs/UPGRADING.md\n@@ -3 +3,2 @@ ## a\n-| old |\n+| new |\n+++ b/not-a-header\n@@ -9,0 +11 @@\n+| z |\n\\ No newline at end of file\n\u{1}0123abcdef 2026-10-20\n";
    let changes = parse_log(log);
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].commit, "abcdef0123");
    assert_eq!(changes[0].date, "2026-10-21");
    let hunks: Vec<(usize, usize, &[String])> = changes[0]
        .hunks
        .iter()
        .map(|hunk| (hunk.start, hunk.added, hunk.removed.as_slice()))
        .collect();
    assert_eq!(
        hunks,
        [(3, 2, &["| old |".to_owned()][..]), (11, 1, &[][..])]
    );
    assert!(changes[1].hunks.is_empty());
}

#[test]
fn a_rename_whose_old_and_new_title_counts_differ_is_reported() {
    let renamed = change("3333333333", 3, 1, &["## old-a", "## old-extra"]);
    let found = breaks(HEAD, &[renamed]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("docs/UPGRADING.md: commit `33333333`（2026-10-21） is where section(s) `old-a`, `old-extra` became `a`, but the counts differ"), "{found:?}");
}

#[test]
fn one_for_one_renames_and_sections_created_or_deleted_alone_are_followed() {
    let renamed = change("3333333333", 3, 1, &["## old-a"]);
    assert!(breaks(HEAD, &[renamed]).is_empty());
    let created = change("4444444444", 3, 1, &[]);
    assert!(breaks(HEAD, &[created]).is_empty());
}
