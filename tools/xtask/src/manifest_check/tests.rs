use super::direction;
use super::{shared_dependencies, violations, workspace_lints_violations};
use serde_json::{Value, json};
use std::path::Path;

const ROOT: &str = "[workspace]\nmembers = [\"a\"]\n\n[workspace.dependencies]\nserde = \"1\"\nkxed-core = { path = \"crates/core\" }\n";

fn member(text: &str) -> Vec<(String, String)> {
    vec![("a/Cargo.toml".to_owned(), text.to_owned())]
}

#[test]
fn members_that_inherit_or_use_unlisted_dependencies_pass() {
    let shared = shared_dependencies(ROOT).unwrap();
    let text = "[package]\nname = \"a\"\n\n[dependencies]\nserde = { workspace = true, features = [\"derive\"] }\nkxed-core.workspace = true\ntokio = \"1\"\n";
    assert!(violations(&shared, &member(text)).unwrap().is_empty());
    let none = shared_dependencies("[workspace]\nmembers = []\n").unwrap();
    let local = "[dependencies]\nserde = \"1\"\nkxed-core = { path = \"../core\" }\n";
    assert!(violations(&none, &member(local)).unwrap().is_empty());
}

#[test]
fn a_restated_version_or_internal_path_fails_in_every_dependency_table() {
    let shared = shared_dependencies(ROOT).unwrap();
    let text = "[dependencies]\nserde = \"1\"\n\n[dev-dependencies]\nkxed-core = { path = \"../crates/core\", features = [\"testing\"] }\n\n[target.'cfg(unix)'.build-dependencies]\nserde = { version = \"1\", workspace = false }\n";
    let found = violations(&shared, &member(text)).unwrap();
    assert_eq!(
        found,
        [
            "a/Cargo.toml: [dependencies] serde must use `workspace = true`",
            "a/Cargo.toml: [dev-dependencies] kxed-core must use `workspace = true`",
            "a/Cargo.toml: [target.cfg(unix).build-dependencies] serde must use `workspace = true`",
        ]
    );
}

#[test]
fn only_a_crates_own_dev_dependency_may_skip_the_workspace_entry() {
    let shared = shared_dependencies(ROOT).unwrap();
    let own = "[package]\nname = \"kxed-core\"\n\n[dev-dependencies]\nkxed-core = { path = \".\", features = [\"testing\"] }\n";
    assert!(violations(&shared, &member(own)).unwrap().is_empty());
    for entry in [
        "{ path = \".\", version = \"0.0.1-alpha\", features = [\"testing\"] }",
        "{ workspace = true, features = [\"testing\"] }",
    ] {
        let resolved =
            format!("[package]\nname = \"kxed-core\"\n\n[dev-dependencies]\nkxed-core = {entry}\n");
        assert_eq!(
            violations(&shared, &member(&resolved)).unwrap(),
            [
                "a/Cargo.toml: [dev-dependencies] kxed-core is the crate itself; write only `path = \".\"` so `cargo package` strips it"
            ],
            "{entry}"
        );
    }
    let other = "[package]\nname = \"a\"\n\n[dev-dependencies]\nkxed-core = { path = \"../crates/core\" }\n";
    assert_eq!(
        violations(&shared, &member(other)).unwrap(),
        ["a/Cargo.toml: [dev-dependencies] kxed-core must use `workspace = true`"]
    );
}

/// `(name, dir, [(dependency, kind, optional)])` 组成的 `cargo metadata --no-deps` 输出。
fn metadata(packages: &[Fixture]) -> Value {
    let packages: Vec<Value> = packages
        .iter()
        .map(|(name, dir, dependencies)| {
            let dependencies: Vec<Value> = dependencies
                .iter()
                .map(|(name, kind, optional)| json!({"name": name, "kind": kind, "optional": optional}))
                .collect();
            json!({"name": name, "manifest_path": format!("/w/{dir}/Cargo.toml"), "dependencies": dependencies})
        })
        .collect();
    json!({ "packages": packages })
}

type Fixture<'a> = (&'a str, &'a str, &'a [(&'a str, Option<&'a str>, bool)]);

fn layered(extra: &[Fixture]) -> Vec<String> {
    let base: [Fixture; 17] = [
        ("kxed-duration", "crates/duration", &[]),
        ("kxed-i18n", "crates/i18n", &[("serde", None, false)]),
        ("kxed-view-core", "crates/view-core", &[]),
        ("kxed-view-macros", "crates/view-macros", &[]),
        (
            "kxed-view",
            "crates/view",
            &[
                ("kxed-view-core", None, false),
                ("kxed-view-macros", None, false),
            ],
        ),
        (
            "kxed-utils",
            "crates/utils",
            &[
                ("kxed-duration", None, false),
                ("kxed-view-core", None, false),
            ],
        ),
        (
            "kxed-macros",
            "crates/macros",
            &[("kxed-duration", None, false)],
        ),
        (
            "kxed-core",
            "crates/core",
            &[
                ("serde", None, false),
                ("kxed-macros", None, false),
                ("kxed-utils", None, false),
                ("kxed-view-core", None, false),
            ],
        ),
        (
            "kxed-web-site",
            "crates/web-site",
            &[("kxed-core", None, false), ("kxed-utils", None, false)],
        ),
        (
            "kxed-cli-ops",
            "crates/cli-ops",
            &[("kxed-core", None, false), ("kxed-utils", None, false)],
        ),
        (
            "kxed-livecell",
            "crates/livecell",
            &[
                ("kxed-core", Some("dev"), false),
                ("kxed-i18n", None, false),
                ("kxed-utils", None, false),
            ],
        ),
        (
            "kxed-runtime",
            "crates/runtime",
            &[
                ("kxed-core", None, false),
                ("kxed-macros", None, true),
                ("kxed-duration", None, true),
            ],
        ),
        (
            "kxed-plugins",
            "crates/plugins",
            &[
                ("kxed-core", None, false),
                ("kxed-runtime", None, true),
                ("kxed-livecell", None, true),
                ("kxed-macros", None, true),
            ],
        ),
        (
            "kxed-ledger",
            "crates/ledger",
            &[("kxed-core", None, false), ("kxed-plugins", None, false)],
        ),
        (
            "kxed-spreadsheet",
            "crates/spreadsheet",
            &[("kxed-core", None, false), ("kxed-plugins", None, false)],
        ),
        (
            "kxed",
            "crates/kxed",
            &[
                ("kxed-runtime", None, false),
                ("kxed-utils", None, false),
                ("kxed-plugins", None, true),
                ("kxed-livecell", None, true),
            ],
        ),
        (
            "kxed-smoke",
            "crates/smoke",
            &[("kxed", None, false), ("kxed-runtime", None, true)],
        ),
    ];
    let mut packages = base.to_vec();
    packages.retain(|(name, _, _)| !extra.iter().any(|(replaced, _, _)| replaced == name));
    packages.extend_from_slice(extra);
    let packages = direction::packages(&metadata(&packages), Path::new("/w")).unwrap();
    direction::violations(&packages)
}

#[test]
fn the_layout_dependency_direction_holds_and_dev_dependencies_are_exempt() {
    assert_eq!(layered(&[]), Vec::<String>::new());
}

#[test]
fn reversed_layer_edges_and_mandatory_facade_optional_crates_are_reported() {
    let cases: [(Fixture, &str); 8] = [
        (
            ("kxed-utils", "crates/utils", &[("kxed-core", None, false)]),
            "kxed-utils -> kxed-core: kxed-utils may depend only on [kxed-duration, kxed-view-core]",
        ),
        (
            (
                "kxed-macros",
                "crates/macros",
                &[("kxed-core", None, false)],
            ),
            "kxed-macros -> kxed-core: kxed-macros may depend only on [kxed-duration, kxed-utils]",
        ),
        (
            ("kxed-i18n", "crates/i18n", &[("kxed-core", None, false)]),
            "kxed-i18n -> kxed-core: kxed-i18n may depend only on []",
        ),
        (
            (
                "kxed-livecell",
                "crates/livecell",
                &[("kxed-i18n", None, false), ("kxed-plugins", None, true)],
            ),
            "kxed-livecell -> kxed-plugins: kxed-livecell may depend only on [kxed-core, kxed-i18n, kxed-utils, kxed-view]",
        ),
        (
            ("kxed-core", "crates/core", &[("kxed-runtime", None, false)]),
            "kxed-core -> kxed-runtime: kxed-core may depend only on [kxed-macros, kxed-duration, kxed-utils, kxed-view-core]",
        ),
        (
            (
                "kxed-runtime",
                "crates/runtime",
                &[("kxed-core", None, false), ("kxed-plugins", None, true)],
            ),
            "kxed-runtime -> kxed-plugins: kxed-runtime may depend only on [kxed-core, kxed-macros, kxed-duration, kxed-utils]",
        ),
        (
            (
                "kxed-plugins",
                "crates/plugins",
                &[("kxed-core", None, false), ("kxed", None, true)],
            ),
            "kxed-plugins -> kxed: kxed-plugins may depend only on [kxed-core, kxed-web-site, kxed-macros, kxed-duration, kxed-i18n, kxed-utils, kxed-view, kxed-livecell, kxed-runtime]",
        ),
        (
            ("kxed", "crates/kxed", &[("kxed-plugins", None, false)]),
            "kxed -> kxed-plugins: the facade selects kxed-plugins only through optional dependencies behind features",
        ),
    ];
    for (fixture, expected) in cases {
        assert_eq!(layered(&[fixture]), [expected], "{}", fixture.0);
    }
}

#[test]
fn a_rule_for_a_crate_that_no_longer_exists_fails_instead_of_passing_silently() {
    let only_core: [Fixture; 1] = [("kxed-core", "crates/core", &[])];
    let packages = direction::packages(&metadata(&only_core), Path::new("/w")).unwrap();
    let found = direction::violations(&packages);
    assert!(
        found.contains(
            &"the dependency direction table names kxed-runtime, which is not a workspace package"
                .to_owned()
        ),
        "{found:?}"
    );
    assert!(
        !found
            .iter()
            .any(|problem| problem.contains("names kxed-core,")),
        "{found:?}"
    );
}

#[test]
fn workspace_members_must_inherit_workspace_lints() {
    let ok = "[package]\nname = \"a\"\n\n[lints]\nworkspace = true\n";
    let inline = "lints.workspace = true\n\n[package]\nname = \"b\"\n";
    let missing = "[package]\nname = \"c\"\n";
    let disabled = "[package]\nname = \"d\"\n\n[lints]\nworkspace = false\n";
    let members = vec![
        ("a/Cargo.toml".to_owned(), ok.to_owned()),
        ("b/Cargo.toml".to_owned(), inline.to_owned()),
        ("c/Cargo.toml".to_owned(), missing.to_owned()),
        ("d/Cargo.toml".to_owned(), disabled.to_owned()),
    ];
    let found = workspace_lints_violations(&members).unwrap();
    assert_eq!(
        found,
        [
            "c/Cargo.toml: must declare `[lints] workspace = true`",
            "d/Cargo.toml: must declare `[lints] workspace = true`",
        ]
    );
}
