use super::naming::{expected_package, facade_features, violations};
use toml::Table;

fn manifest(path: &str, text: &str) -> (String, String) {
    (path.to_owned(), text.to_owned())
}

#[test]
fn package_names_follow_their_directory() {
    let plugin_root = |dir: &str| dir == "plugins/seaorm";
    let cases = [
        ("crates/core", "kxed-core"),
        ("capabilities/task", "kxed-task"),
        ("plugins/object-store", "kxed-plugin-object-store"),
        ("plugins/seaorm/macros", "kxed-plugin-seaorm-macros"),
        ("plugins/livecell/plugin", "kxed-plugin-livecell"),
        ("plugins/livecell/sdui", "kxed-livecell-sdui"),
        ("plugins/livecell/engine", "kxed-livecell"),
        ("examples/grpc", "kxed-example-grpc"),
        (
            "crates/macros/tests/fixtures/renamed-event",
            "kxed-renamed-event",
        ),
        ("tools/xtask", "xtask"),
    ];
    for (dir, name) in cases {
        assert_eq!(
            expected_package(dir, &plugin_root).as_deref(),
            Some(name),
            "{dir}"
        );
    }
    assert_eq!(expected_package("scripts/tool", &plugin_root), None);
}

#[test]
fn misnamed_packages_binaries_and_features_fail() {
    let manifests = [
        manifest("Cargo.toml", "[workspace]\nmembers = []\n"),
        manifest("crates/macros/tests/fixtures/renamed-event/Cargo.toml", "[package]\nname = \"renamed-event-consumer\"\n"),
        manifest("examples/grpc/Cargo.toml", "[package]\nname = \"kxed-example-grpc\"\n\n[[bin]]\nname = \"kxed-grpc\"\npath = \"src/main.rs\"\n"),
        manifest("benchmark/Cargo.toml", "[package]\nname = \"kxed-bench\"\n\n[[bin]]\nname = \"kxed-bench-compare\"\npath = \"src/bin/compare/main.rs\"\n\n[[bin]]\nname = \"kxed-fabric-node\"\npath = \"src/bin/fabric_node/main.rs\"\n"),
        manifest("fuzz/Cargo.toml", "[package]\nname = \"kxed-fuzz\"\n\n[[bin]]\nname = \"task_payload\"\npath = \"fuzz_targets/task_payload.rs\"\n\n[[bin]]\nname = \"totp_input\"\npath = \"src/bin/totp_input/main.rs\"\n"),
        manifest("plugins/seaorm/Cargo.toml", "[package]\nname = \"kxed-plugin-seaorm\"\n\n[features]\nrust_decimal = []\ndecimal = []\npostgres = []\n"),
        manifest("plugins/cache/Cargo.toml", "[package]\nname = \"kxed-plugin-cache\"\n\n[features]\nredis = []\nstorage-sql = []\n"),
        manifest("plugins/livecell/fly/Cargo.toml", "[package]\nname = \"kxed-livecell-fly\"\n\n[features]\nseaorm = []\nseaorm-postgres = [\"seaorm\", \"sea-orm/sqlx-postgres\"]\nstorage-sqlite = [\"seaorm\"]\n"),
        manifest("crates/smoke/Cargo.toml", "[package]\nname = \"kxed-smoke\"\n\n[features]\ntask-postgres = [\"kxed/task-postgres\"]\n"),
    ];
    assert_eq!(
        violations(&manifests).unwrap(),
        [
            "crates/macros/tests/fixtures/renamed-event/Cargo.toml: package `renamed-event-consumer` should be `kxed-renamed-event`, the name its directory gives; register a deliberate exception in code_shape/naming/exceptions.rs and docs/NAMING.md",
            "examples/grpc/Cargo.toml: example declares [[bin]] `kxed-grpc`; an example binary is named after its package",
            "benchmark/Cargo.toml: [[bin]] `kxed-bench-compare` lives at `src/bin/compare/main.rs`; put it at `src/bin/bench_compare/main.rs`",
            "fuzz/Cargo.toml: [[bin]] `totp_input` lives at `src/bin/totp_input/main.rs`; put it at `fuzz_targets/totp_input.rs`",
            "plugins/seaorm/Cargo.toml: feature `rust_decimal` is not kebab-case",
            "plugins/cache/Cargo.toml: feature `redis` selects a storage backend; name it `storage-redis`",
            "plugins/livecell/fly/Cargo.toml: feature `seaorm-postgres` selects a storage backend; name it `storage-postgres`",
        ]
    );
}

#[test]
fn facade_features_name_the_inner_feature_they_forward() {
    let features: Table = "\
        auth-session = [\"auth\", \"session\", \"kxed-plugin-auth/session\"]\n\
        task-postgres = [\"kxed-task/storage-postgres\"]\n\
        livecell-fly-seaorm = [\"livecell-fly\", \"kxed-livecell-fly/seaorm\", \"kxed-plugin-livecell/fly-seaorm\"]\n\
        seaorm-postgres = [\"dep:kxed-plugin-seaorm\", \"kxed-plugin-seaorm/postgres\", \"kxed-plugin-auth?/storage-postgres\"]\n\
        testing = [\"kxed-core/testing\", \"kxed-plugin-http-client?/testing\"]\n"
        .parse()
        .unwrap();
    assert!(facade_features(&features).is_empty());
    let renamed: Table = "livecell-fly-seaorm = [\"kxed-plugin-livecell/fly-database\"]\n"
        .parse()
        .unwrap();
    assert_eq!(
        facade_features(&renamed),
        ["crates/kxed/Cargo.toml: feature `livecell-fly-seaorm` forwards `kxed-plugin-livecell/fly-database`; name it `livecell-fly-database`"]
    );
}
