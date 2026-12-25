use super::cases::failures;

fn check(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    failures("crates/x/src/tests.rs", &lines)
}

#[test]
fn sentence_names_and_entries_pass() {
    let source = "#[test]\nfn replies_round_trip_with_metadata() {}\n#[tokio::test(flavor = \"multi_thread\")]\n#[ignore = \"requires a shared database\"]\nasync fn shared_database_contract() {}\n#[kxed::tokio::test]\nasync fn worker_entry() {}\n#[test_case(1)]\nfn ok() {}\n";
    assert_eq!(check(source), Vec::<String>::new());
}

#[test]
fn prefixed_short_and_unsplit_round_trip_names_fail() {
    let source = "#[test]\nfn test_databases_are_removed() {}\n#[test]\n/// 说明\n#[should_panic]\nfn status_roundtrip_keeps_the_gate() {}\n#[test]\nfn bulk() {}\n";
    assert_eq!(
        check(source),
        [
            "crates/x/src/tests.rs:2: test `test_databases_are_removed` starts with `test_`; name the observed contract as a sentence",
            "crates/x/src/tests.rs:6: test `status_roundtrip_keeps_the_gate` writes `roundtrip`; write `round_trip`",
            "crates/x/src/tests.rs:8: test `bulk` has 1 word(s); name it as a sentence, or `<role>_entry` for a child-process entry",
        ]
    );
}

#[test]
fn a_shared_store_case_without_ignore_fails() {
    let source = "#[tokio::test]\nasync fn shared_redis_counts_the_source() {}\n";
    assert_eq!(
        check(source),
        [
            "crates/x/src/tests.rs:2: test `shared_redis_counts_the_source` runs against a shared real store but has no #[ignore]; the rounds select it by name"
        ]
    );
}

#[test]
fn a_shared_case_that_names_no_store_fails() {
    let source = "#[tokio::test]\n#[ignore = \"requires a dedicated Redis\"]\nasync fn shared_backend_counts_the_source() {}\n";
    assert_eq!(
        check(source),
        [
            "crates/x/src/tests.rs:3: test `shared_backend_counts_the_source` starts with `shared_` but names no shared store; `shared_` is followed by one of database_, redis_"
        ]
    );
}
