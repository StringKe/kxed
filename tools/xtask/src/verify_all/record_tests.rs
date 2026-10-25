use super::index::{insert, CONSUMER_SECTION, FULL_SECTION, OTHER_SECTION};
use super::record::{publish, render, write_progress, Run};
use super::tests::{record, run};
use super::{initial_results, Phase};
use crate::docs_check::{doc_names, fault_matrix, verification_claims, verification_counts};
use crate::docs_check::{verification_index, verification_unknowns, Tracked};
use crate::support::evidence::Verdict;
use std::collections::{BTreeMap, BTreeSet};

const HEAD: &str = "| 日期 | 代码身份 | 结果计数 |\n| --- | --- | --- |\n";

fn readme() -> String {
    format!("# 验收记录\n\n## 状态词汇\n\n| 词 | 含义 |\n| --- | --- |\n| PASS | 已测通过 |\n\n{FULL_SECTION}\n\n{HEAD}| [old](old.md) | `x` | y |\n\n{OTHER_SECTION}\n\n说明。\n\n{HEAD}\n{CONSUMER_SECTION}\n\n{HEAD}\n## 收口与门禁\n\n{HEAD}| [gate](gate.md) | `g` | z |\n")
}

/// 按 `--only`/`--skip` 选出的阶段建一次运行，选中阶段的步骤用 `verdicts` 的结论。
fn scoped(scope: &[Phase], verdicts: &[Verdict]) -> Run {
    let mut results = initial_results(scope);
    for (phase, records) in &mut results {
        if scope.contains(phase) {
            *records = verdicts
                .iter()
                .enumerate()
                .map(|(at, verdict)| record(&format!("{}-{at}", phase.name()), *verdict))
                .collect();
        }
    }
    let mut built = run(results);
    built.scope = scope.to_vec();
    built
}

/// 记录与索引行交给 docs-check 中作用于 `docs/verification/` 的全部规则，返回失败清单。
fn docs_check_failures(run: &Run) -> Vec<String> {
    let name = run.file_name();
    let document = format!("docs/verification/{name}");
    let record = render(run);
    let index = insert(&readme(), run).unwrap();
    let known = crate::support::workspace_root().join("docs/KNOWN-ISSUES.md");
    let rows = fault_matrix::row_anchors(&std::fs::read_to_string(known).unwrap());
    let tracked = Tracked::new([document.clone(), "docs/KNOWN-ISSUES.md".to_owned()]);
    let mut failures = doc_names::check(&[document.as_str()], &[]);
    failures.extend(verification_unknowns::check(
        &document, &record, &tracked, &rows,
    ));
    failures.extend(verification_claims::pass_with_fail(&document, &record));
    let records = BTreeSet::from([name.clone()]);
    failures.extend(verification_index::unindexed(&index, &records));
    failures.extend(verification_index::long_rows(&index));
    failures.extend(verification_index::misplaced_consumer_runs(&index));
    failures.extend(verification_counts::check(
        &index,
        &BTreeMap::from([(name, record.clone())]),
    ));
    let cited = verification_claims::identities(&record, false);
    assert_eq!(
        cited
            .iter()
            .map(|(_, hash)| hash.as_str())
            .collect::<Vec<_>>(),
        [run.revision.as_str()]
    );
    let indexed = verification_claims::identities(&index, true);
    assert!(
        indexed.iter().all(|(_, hash)| hash == run.short()),
        "{index}"
    );
    failures
}

/// 新行所在的节标题。
fn section_of(run: &Run) -> String {
    let index = insert(&readme(), run).unwrap();
    let row = index
        .lines()
        .position(|line| line.contains(&format!("]({})", run.file_name())))
        .unwrap();
    let heading = index
        .lines()
        .take(row)
        .filter(|line| line.starts_with("## "))
        .last()
        .unwrap();
    heading.to_owned()
}

#[test]
fn every_representative_run_produces_a_record_and_an_index_row_that_pass_docs_check() {
    let mut failing = scoped(
        &Phase::ALL,
        &[Verdict::Pass, Verdict::Fail, Verdict::Unknown],
    );
    let check = |verdict, name: &str| crate::perf_smoke::Check {
        verdict,
        name: name.into(),
        measured: "75.09".into(),
        limit: "75.00".into(),
        basis: "SURFACE_BUDGET median".into(),
    };
    let checks = vec![check("PASS", "S2"), check("FAIL", "S16 cpu_us_per_op")];
    let failures = vec!["S16 budget cpu_us_per_op is FAIL".into()];
    failing.perf_smoke = Some(crate::perf_smoke::Report { checks, failures });
    let without_reliability: Vec<Phase> = Phase::ALL
        .into_iter()
        .filter(|phase| *phase != Phase::Reliability)
        .collect();
    let cases = [
        (
            "full PASS",
            scoped(&Phase::ALL, &[Verdict::Pass, Verdict::Pass]),
            FULL_SECTION,
            "PASS 18，FAIL 0，UNKNOWN 0",
        ),
        (
            "full with FAIL and UNKNOWN",
            failing,
            FULL_SECTION,
            "PASS 9，FAIL 9，UNKNOWN 9",
        ),
        (
            "--skip reliability",
            scoped(&without_reliability, &[Verdict::Pass]),
            FULL_SECTION,
            "PASS 8，FAIL 0，UNKNOWN 0",
        ),
        (
            "--only readme-consumer",
            scoped(&[Phase::ReadmeConsumer], &[Verdict::Pass]),
            CONSUMER_SECTION,
            "PASS 1，FAIL 0，UNKNOWN 0",
        ),
        (
            "--only deploy",
            scoped(&[Phase::Deploy], &[Verdict::Fail]),
            OTHER_SECTION,
            "PASS 0，FAIL 1，UNKNOWN 0",
        ),
    ];
    for (case, run, section, counts) in cases {
        assert_eq!(docs_check_failures(&run), Vec::<String>::new(), "{case}");
        assert_eq!(section_of(&run), section, "{case}");
        assert!(
            insert(&readme(), &run)
                .unwrap()
                .contains(&format!("| {counts} |")),
            "{case}"
        );
    }
}

#[test]
fn the_record_in_progress_stays_under_target_and_only_the_finished_run_reaches_the_docs_tree() {
    let root = std::env::temp_dir().join(format!("kxed-verify-all-{}", std::process::id()));
    std::fs::create_dir_all(root.join("docs/verification")).unwrap();
    std::fs::write(root.join("docs/verification/README.md"), readme()).unwrap();
    let mut running = run(initial_results(&Phase::ALL));
    running.pending = Phase::ALL.to_vec();
    let progress = write_progress(&root, &running).unwrap();
    assert!(
        progress.starts_with(root.join("target/verify-all")),
        "{progress:?}"
    );
    let docs = std::fs::read_dir(root.join("docs/verification"))
        .unwrap()
        .count();
    assert_eq!(
        docs, 1,
        "only the index is in the docs tree while phases run"
    );
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    assert_eq!(read("docs/verification/README.md"), readme());
    let published = publish(&root, &scoped(&Phase::ALL, &[Verdict::Pass])).unwrap();
    assert_eq!(
        published,
        root.join("docs/verification/2026-10-06-01234567-verify-all.md")
    );
    assert!(
        read("docs/verification/README.md").contains("| `01234567` | PASS 9，FAIL 0，UNKNOWN 0 |")
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_index_gets_one_row_at_the_top_of_its_section_and_a_rerun_updates_it_in_place() {
    let first = scoped(&Phase::ALL, &[Verdict::Pass, Verdict::Unknown]);
    let updated = insert(&readme(), &first).unwrap();
    let lines: Vec<&str> = updated.lines().collect();
    let separator = lines.iter().position(|line| *line == FULL_SECTION).unwrap() + 3;
    assert_eq!(lines[separator], "| --- | --- | --- |");
    assert_eq!(lines[separator + 1], "| [2026-10-06 本机 01234567 verify-all](2026-10-06-01234567-verify-all.md) | `01234567` | PASS 9，FAIL 0，UNKNOWN 9 |");
    assert_eq!(lines[separator + 2], "| [old](old.md) | `x` | y |");
    assert_eq!(
        updated.replace(&format!("{}\n", lines[separator + 1]), ""),
        readme()
    );
    let rerun = insert(&updated, &scoped(&Phase::ALL, &[Verdict::Pass])).unwrap();
    assert_eq!(rerun.lines().count(), updated.lines().count(), "{rerun}");
    assert!(
        rerun.contains("| `01234567` | PASS 9，FAIL 0，UNKNOWN 0 |"),
        "{rerun}"
    );
}

#[test]
fn an_index_without_the_section_of_the_run_is_rejected_instead_of_filling_another_section() {
    let full = run(Vec::new());
    assert!(insert("# no table\n", &full).is_err());
    let other_sections = format!("{CONSUMER_SECTION}\n\n{HEAD}");
    assert!(insert(&other_sections, &full).is_err());
    let empty_section = format!("{FULL_SECTION}\n\n说明。\n\n{other_sections}");
    assert!(
        insert(&empty_section, &full).is_err(),
        "the table of a later section is not the verify-all table"
    );
}
