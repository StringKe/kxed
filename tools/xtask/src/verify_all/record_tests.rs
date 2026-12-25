use super::record::{publish, write_progress};
use super::tests::run;
use super::{Phase, initial_results};

#[test]
fn the_record_in_progress_stays_under_target_and_only_the_finished_run_reaches_docs_verification() {
    let root = std::env::temp_dir().join(format!("kxed-verify-all-{}", std::process::id()));
    let mut running = run(initial_results(&Phase::ALL));
    running.pending = Phase::ALL.to_vec();
    let progress = write_progress(&root, &running).unwrap();
    assert!(
        progress.starts_with(root.join("target/verify-all")),
        "{progress:?}"
    );
    assert!(
        !root.join("docs/verification").exists(),
        "nothing reaches docs/verification while phases run"
    );
    let published = publish(&root, &run(initial_results(&Phase::ALL))).unwrap();
    assert_eq!(
        published,
        root.join("docs/verification/2026-10-06-01234567-verify-all.md")
    );
    assert!(
        std::fs::read_to_string(published)
            .unwrap()
            .starts_with("# 2026-10-06 本机 01234567 verify-all\n")
    );
    std::fs::remove_dir_all(&root).unwrap();
}
