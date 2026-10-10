use crate::code_shape::copies::diverged;

const PAIR: [&str; 2] = ["crates/a/stop.rs", "tools/b/stop.rs"];

fn some(text: &str) -> Option<Vec<u8>> {
    Some(text.as_bytes().to_vec())
}

#[test]
fn identical_copies_pass() {
    assert_eq!(diverged(&PAIR, &[some("a\nb\n"), some("a\nb\n")]), None);
}

#[test]
fn a_diverged_copy_names_the_first_differing_line() {
    let failure = diverged(&PAIR, &[some("a\nb\nc\n"), some("a\nB\nc\n")]).unwrap();
    assert!(
        failure.starts_with("tools/b/stop.rs:2: differs from crates/a/stop.rs"),
        "{failure}"
    );
}

#[test]
fn a_missing_copy_fails() {
    let failure = diverged(&PAIR, &[some("a\n"), None]).unwrap();
    assert!(failure.contains("must both exist"), "{failure}");
}
