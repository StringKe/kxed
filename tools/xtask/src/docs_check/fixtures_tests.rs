use super::fixtures::check;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn a_list_matching_the_fixture_directories_passes() {
    let source = "- [`a`](fixtures/a) first\n- [`b`](fixtures/b/) second\n";
    assert!(check(source, &names(&["a", "b"])).is_empty());
}

#[test]
fn an_unlisted_fixture_and_a_stale_entry_both_fail() {
    let source = "- [`a`](fixtures/a)\n- [`gone`](fixtures/gone)\n";
    let failures = check(source, &names(&["a", "new"]));
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].contains("fixtures/new"), "{failures:?}");
    assert!(failures[1].contains("fixtures/gone"), "{failures:?}");
}
