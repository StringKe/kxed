use super::{check_nav, NavConfig, NavGroup, NavPage, NavPath, NavSection};

fn section(key: &str, pages: &[&str]) -> NavSection {
    NavSection {
        key: key.to_owned(),
        title: key.to_owned(),
        group: vec![NavGroup {
            title: "组".to_owned(),
            pages: pages
                .iter()
                .map(|path| NavPage {
                    path: (*path).to_owned(),
                    slug: path
                        .rsplit('/')
                        .next()
                        .and_then(|name| name.strip_suffix(".md"))
                        .unwrap_or("page")
                        .to_ascii_lowercase(),
                    ..NavPage::default()
                })
                .collect(),
        }],
        ..NavSection::default()
    }
}

fn check(sections: Vec<NavSection>) -> Result<(), String> {
    check_nav(&NavConfig { section: sections })
}

#[test]
fn a_landing_route_and_reading_paths_must_point_at_listed_pages() {
    let mut tutorial = section("a", &["docs/X.md"]);
    tutorial.landing = Some("/docs/guide".to_owned());
    tutorial.path = vec![NavPath {
        title: "读".to_owned(),
        text: "说明".to_owned(),
        steps: vec!["docs/X.md".to_owned()],
    }];
    assert!(check(vec![tutorial.clone()]).is_ok());
    tutorial.landing = Some("/docs/a/x".to_owned());
    assert!(check(vec![tutorial.clone()]).is_err());
    tutorial.landing = Some("/docs/guide".to_owned());
    tutorial.path[0].steps = vec!["docs/missing.md".to_owned()];
    assert!(check(vec![tutorial]).is_err());
}

#[test]
fn the_overview_address_defaults_to_the_section_prefix_and_cannot_be_shared() {
    assert_eq!(section("a", &["docs/X.md"]).landing_route(), "/docs/a");
    let mut second = section("b", &["docs/Y.md"]);
    second.prefix = Some("a".to_owned());
    let error = check(vec![section("a", &["docs/X.md"]), second]).unwrap_err();
    assert!(error.contains("used by another section"), "{error}");
}

#[test]
fn a_valid_navigation_passes() {
    assert!(check(vec![
        section("a", &["README.md"]),
        section("b", &["docs/X.md"])
    ])
    .is_ok());
}

#[test]
fn a_page_listed_in_two_sections_is_rejected() {
    let error = check(vec![
        section("a", &["docs/X.md"]),
        section("b", &["docs/X.md"]),
    ])
    .unwrap_err();
    assert!(error.contains("listed twice"), "{error}");
}

#[test]
fn section_keys_must_be_unique_and_sections_need_pages() {
    let error = check(vec![
        section("a", &["docs/X.md"]),
        section("a", &["docs/Y.md"]),
    ])
    .unwrap_err();
    assert!(error.contains("key a is used twice"), "{error}");
    assert!(check(vec![section("a", &[])]).is_err());
    assert!(check(vec![]).is_err());
}

#[test]
fn slugs_are_lowercase_words_and_unique_within_a_section() {
    let mut named = section("a", &["docs/X.md"]);
    named.group[0].pages[0].slug = "Start_Here".to_owned();
    assert!(check(vec![named]).is_err());
    let mut clash = section("a", &["docs/X.md", "docs/Y.md"]);
    clash.group[0].pages[1].slug = "x".to_owned();
    assert!(check(vec![clash]).unwrap_err().contains("shares the slug"));
    let mut prefixed = section("a", &["docs/X.md"]);
    prefixed.prefix = Some("Guide".to_owned());
    assert!(check(vec![prefixed]).is_err());
}

#[test]
fn paths_must_be_repository_relative_markdown() {
    assert!(check(vec![section("a", &["/etc/x.md"])]).is_err());
    assert!(check(vec![section("a", &["docs/../x.md"])]).is_err());
    assert!(check(vec![section("a", &["docs/x.txt"])]).is_err());
}
