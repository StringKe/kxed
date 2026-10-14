use super::Tracked;

#[test]
fn the_third_party_readme_is_checked_and_the_upstream_copies_are_not() {
    let tracked = Tracked::new(
        [
            "third_party/README.md",
            "third_party/fred/README.md",
            "third_party/fred/docs/CHANGELOG.md",
            ".stdai/help/README.md",
            "docs/SPEC.md",
        ]
        .map(str::to_owned),
    );
    let checked: Vec<&str> = tracked.markdown().collect();
    assert_eq!(checked, ["docs/SPEC.md", "third_party/README.md"]);
}
