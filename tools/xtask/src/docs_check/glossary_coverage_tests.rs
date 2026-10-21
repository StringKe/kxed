use super::glossary_coverage::{check, exported_types, is_root};
use super::Tracked;

const LIB: &str = "mod config;\nmod plugin;\npub mod testing;\n\n/// 说明\npub use config::{CacheConfig, MAX_KEY_BYTES};\npub use plugin::{\n    CacheCapability,\n    CachePlugin as Plugin,\n    cache_key,\n};\n#[doc(hidden)]\npub use plugin::HiddenThing;\n#[cfg(any(\n    feature = \"a\",\n    feature = \"b\"\n))]\npub use crate::ctx::AppCtxCache as _;\npub use bytes::Bytes;\npub use kxed_core::Json;\npub use kxed_livecell::*;\npub use kxed_core::{key_of, AppErr as __AppErr};\npub mod __private {\n    pub use inner::Indented;\n}\npub(crate) use config::Private;\npub use testing::FakeCache;\n";

fn names(source: &str) -> Vec<String> {
    exported_types(source)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

#[test]
fn exported_types_follow_aliases_and_skip_hidden_external_and_glob_exports() {
    assert_eq!(
        names(LIB),
        [
            "CacheConfig",
            "CacheCapability",
            "Plugin",
            "AppCtxCache",
            "Json",
            "FakeCache"
        ]
    );
    let lines: Vec<usize> = exported_types(LIB)
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    assert_eq!(lines, [6, 7, 7, 18, 20, 27]);
}

#[test]
fn same_line_attributes_and_comments_do_not_swallow_exports() {
    let source = "mod a;\n#[cfg(feature = \"x\")] pub use a::Gated;\npub use a::Trailing; // 说明 ]\npub use a::{\n    First, // 组内说明\n    Second,\n};\n#[doc(hidden)] pub use a::Hidden;\npub use a::Last;\n";
    assert_eq!(
        names(source),
        ["Gated", "Trailing", "First", "Second", "Last"]
    );
    let lines: Vec<usize> = exported_types(source)
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    assert_eq!(lines, [2, 3, 4, 4, 9]);
}

#[test]
fn inline_public_modules_export_but_hidden_private_and_nested_items_do_not() {
    let source = "mod api;\npub use api::AppErr;\n/// 主题模块\npub mod http {\n    pub use crate::protocol::{MethodRoute, Router};\n    pub use axum::http::StatusCode;\n    pub mod extract {\n        pub use kxed_core::{\n            ClientIp,\n            IdempotencyKeyHeader,\n        };\n    }\n}\npub mod plugin;\n#[doc(hidden)]\npub mod internals {\n    pub use crate::Hidden;\n}\n#[doc(hidden)]\npub mod flagged;\npub use api::AfterFlag;\nmod tests {\n    pub use super::Private;\n}\nfn helper() {\n    pub use crate::InBody;\n}\npub use api::Last;\n";
    assert_eq!(
        names(source),
        [
            "AppErr",
            "MethodRoute",
            "Router",
            "ClientIp",
            "IdempotencyKeyHeader",
            "AfterFlag",
            "Last"
        ]
    );
    let lines: Vec<usize> = exported_types(source)
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    assert_eq!(lines, [2, 5, 5, 8, 8, 21, 28]);
}

#[test]
fn a_type_missing_from_the_glossary_is_reported_once() {
    let glossary = "| 术语 | 定义 |\n| --- | --- |\n| Plugin | `CacheConfigs` 不是同一个名字 |\n| AppCtxCache | `ctx.cache()?` |\n";
    let sources = [
        (
            "plugins/cache/src/lib.rs".to_owned(),
            "pub use plugin::{CacheConfig, Plugin};\nmod plugin;\n".to_owned(),
        ),
        (
            "crates/kxed/src/prelude.rs".to_owned(),
            "pub use crate::plugins::cache::{AppCtxCache as _, CacheConfig};\n".to_owned(),
        ),
    ];
    assert_eq!(
        check(glossary, &sources),
        ["plugins/cache/src/lib.rs:1: exports `CacheConfig`, which docs/GLOSSARY.md does not mention; add a glossary entry for it"]
    );
    let covered = format!("{glossary}| CacheConfig | 缓存配置 |\n");
    assert_eq!(check(&covered, &sources), Vec::<String>::new());
}

#[test]
fn crate_roots_are_the_prelude_and_lib_files_next_to_a_manifest() {
    let tracked = Tracked::new(
        [
            "plugins/cache/Cargo.toml",
            "plugins/cache/src/lib.rs",
            "plugins/cache/tests/fixtures/app/src/lib.rs",
            "plugins/livecell/sdui/Cargo.toml",
            "plugins/livecell/sdui/src/lib.rs",
            "capabilities/task/Cargo.toml",
            "capabilities/task/src/lib.rs",
            "crates/core/Cargo.toml",
            "crates/core/src/lib.rs",
            "crates/fabric/Cargo.toml",
            "crates/fabric/src/lib.rs",
            "crates/kxed/Cargo.toml",
            "crates/kxed/src/lib.rs",
            "crates/kxed/src/plugins.rs",
            "crates/kxed/src/prelude.rs",
        ]
        .map(str::to_owned),
    );
    let roots: Vec<&str> = tracked
        .files()
        .filter(|path| is_root(path, &tracked))
        .collect();
    assert_eq!(
        roots,
        [
            "capabilities/task/src/lib.rs",
            "crates/core/src/lib.rs",
            "crates/kxed/src/lib.rs",
            "crates/kxed/src/plugins.rs",
            "crates/kxed/src/prelude.rs",
            "plugins/cache/src/lib.rs",
            "plugins/livecell/sdui/src/lib.rs"
        ]
    );
}
