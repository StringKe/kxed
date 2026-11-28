use super::direction;
use super::{shared_dependencies, violations};
use serde_json::{json, Value};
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
            ["a/Cargo.toml: [dev-dependencies] kxed-core is the crate itself; write only `path = \".\"` so `cargo package` strips it"],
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
    let base: [Fixture; 19] = [
        (
            "kxed-core",
            "crates/core",
            &[("serde", None, false), ("kxed-macros", None, false)],
        ),
        ("kxed-duration", "crates/duration", &[]),
        (
            "kxed-macros",
            "crates/macros",
            &[("kxed-duration", None, false)],
        ),
        (
            "kxed-fabric",
            "crates/fabric",
            &[("kxed-core", None, false)],
        ),
        (
            "kxed-task",
            "capabilities/task",
            &[("kxed-core", None, false), ("kxed-macros", None, false)],
        ),
        (
            "kxed-event",
            "capabilities/event",
            &[("kxed-fabric", None, false)],
        ),
        (
            "kxed-presence",
            "capabilities/presence",
            &[("kxed-fabric", None, false)],
        ),
        (
            "kxed-procedure",
            "capabilities/procedure",
            &[("kxed-core", None, false), ("kxed-macros", None, false)],
        ),
        (
            "kxed-resident",
            "capabilities/resident",
            &[("kxed-fabric", None, false)],
        ),
        (
            "kxed-i18n",
            "plugins/i18n/catalog",
            &[("serde", None, false)],
        ),
        (
            "kxed-plugin-i18n",
            "plugins/i18n",
            &[("kxed-core", None, false), ("kxed-i18n", None, false)],
        ),
        (
            "kxed-livecell",
            "plugins/livecell/engine",
            &[
                ("kxed-core", Some("dev"), false),
                ("kxed-i18n", None, false),
            ],
        ),
        (
            "kxed-livecell-sdui",
            "plugins/livecell/sdui",
            &[("kxed-livecell", None, false)],
        ),
        (
            "kxed-livecell-fly",
            "plugins/livecell/fly",
            &[("kxed-livecell-sdui", None, false)],
        ),
        ("kxed-plugin-seaorm-macros", "plugins/seaorm/macros", &[]),
        (
            "kxed-plugin-seaorm",
            "plugins/seaorm",
            &[
                ("kxed-core", None, false),
                ("kxed-plugin-seaorm-macros", None, false),
            ],
        ),
        (
            "kxed-plugin-livecell",
            "plugins/livecell/plugin",
            &[
                ("kxed-core", None, false),
                ("kxed-livecell-fly", None, true),
            ],
        ),
        (
            "kxed",
            "crates/kxed",
            &[
                ("kxed-task", None, false),
                ("kxed-plugin-seaorm", None, true),
            ],
        ),
        (
            "kxed-smoke",
            "crates/smoke",
            &[("kxed", None, false), ("kxed-fabric", None, true)],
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
fn plugins_that_reach_the_facade_fabric_or_another_plugins_macros_are_reported() {
    let plugins: [Fixture; 3] = [
        (
            "kxed-plugin-cache",
            "plugins/cache",
            &[
                ("kxed-core", None, false),
                ("kxed-fabric", Some("build"), false),
            ],
        ),
        (
            "kxed-plugin-bad",
            "plugins/bad",
            &[
                ("kxed", None, true),
                ("kxed-plugin-seaorm-macros", None, false),
            ],
        ),
        (
            "kxed-plugin-redis",
            "plugins/redis",
            &[("serde", None, false)],
        ),
    ];
    let found = layered(&plugins);
    assert_eq!(
        found,
        [
            "kxed-plugin-bad -> kxed-plugin-seaorm-macros: only kxed-plugin-seaorm may depend on its proc-macro crate",
            "kxed-plugin-bad -> kxed: official plugins depend only on kxed-core, kxed-procedure and other official plugins",
            "kxed-plugin-cache -> kxed-fabric: official plugins depend only on kxed-core, kxed-procedure and other official plugins",
        ]
    );
}

#[test]
fn reversed_layer_edges_and_a_mandatory_facade_plugin_are_reported() {
    let cases: [(Fixture, &str); 9] = [
        (("kxed-macros", "crates/macros", &[("kxed-core", None, false)]), "kxed-macros -> kxed-core: kxed-macros may depend only on [kxed-duration]"),
        (("kxed-plugin-cache", "plugins/cache", &[("kxed-core", None, false), ("kxed-macros", None, false)]), "kxed-plugin-cache -> kxed-macros: official plugins depend only on kxed-core, kxed-procedure and other official plugins"),
        (("kxed-i18n", "plugins/i18n/catalog", &[("kxed-core", None, false)]), "kxed-i18n -> kxed-core: kxed-i18n may depend only on []"),
        (("kxed-livecell", "plugins/livecell/engine", &[("kxed-i18n", None, false), ("kxed-core", None, false)]), "kxed-livecell -> kxed-core: kxed-livecell may depend only on [kxed-i18n]"),
        (("kxed-core", "crates/core", &[("kxed-fabric", None, false)]), "kxed-core -> kxed-fabric: kxed-core may depend only on [kxed-macros, kxed-duration]"),
        (("kxed-fabric", "crates/fabric", &[("kxed-core", None, false), ("kxed-task", None, false)]), "kxed-fabric -> kxed-task: kxed-fabric may depend only on [kxed-core, kxed-duration]"),
        (("kxed-task", "capabilities/task", &[("kxed-fabric", None, true)]), "kxed-task -> kxed-fabric: kxed-task may depend only on [kxed-core, kxed-macros, kxed-duration]"),
        (("kxed-livecell-fly", "plugins/livecell/fly", &[("kxed-core", Some("build"), false)]), "kxed-livecell-fly -> kxed-core: kxed-livecell-fly may depend only on [kxed-livecell, kxed-livecell-sdui]"),
        (("kxed", "crates/kxed", &[("kxed-plugin-seaorm", None, false)]), "kxed -> kxed-plugin-seaorm: the facade selects official plugins only through optional dependencies behind features"),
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
            &"the dependency direction table names kxed-fabric, which is not a workspace package"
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
