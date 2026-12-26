use super::Tracked;
use super::glossary_coverage::{check, declared_files, exported_types, is_root};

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
    let source = "mod api;\npub use api::AppErr;\n/// 主题模块\npub mod http {\n    pub use crate::protocol::{MethodRoute, Router};\n    pub use http::StatusCode;\n    pub mod extract {\n        pub use kxed_core::{\n            ClientIp,\n            IdempotencyKeyHeader,\n        };\n    }\n}\npub mod plugin;\n#[doc(hidden)]\npub mod internals {\n    pub use crate::Hidden;\n}\n#[doc(hidden)]\npub mod flagged;\npub use api::AfterFlag;\nmod tests {\n    pub use super::Private;\n}\nfn helper() {\n    pub use crate::InBody;\n}\npub use api::Last;\n";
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
fn a_module_name_is_local_only_in_the_block_that_declares_it() {
    let source = "pub use http::Root;\npub mod http {\n    mod route;\n    pub use http::StatusCode;\n    pub use route::Route;\n}\npub use route::External;\n";
    assert_eq!(names(source), ["Root", "Route"]);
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
        [
            "plugins/cache/src/lib.rs:1: exports `CacheConfig`, which docs/reference/GLOSSARY.md does not mention; add a glossary entry for it"
        ]
    );
    let covered = format!("{glossary}| CacheConfig | 缓存配置 |\n");
    assert_eq!(check(&covered, &sources), Vec::<String>::new());
}

#[test]
fn crate_roots_are_the_prelude_and_lib_files_next_to_a_manifest() {
    let tracked = Tracked::new(
        [
            "crates/plugins/Cargo.toml",
            "crates/plugins/src/lib.rs",
            "crates/plugins/tests/fixtures/app/src/lib.rs",
            "crates/livecell/Cargo.toml",
            "crates/livecell/src/lib.rs",
            "crates/runtime/Cargo.toml",
            "crates/runtime/src/lib.rs",
            "crates/core/Cargo.toml",
            "crates/core/src/lib.rs",
            "crates/kxed/Cargo.toml",
            "crates/kxed/src/lib.rs",
            "crates/kxed/src/plugins/mod.rs",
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
            "crates/core/src/lib.rs",
            "crates/kxed/src/lib.rs",
            "crates/kxed/src/plugins/mod.rs",
            "crates/kxed/src/prelude.rs",
            "crates/livecell/src/lib.rs",
            "crates/plugins/src/lib.rs",
            "crates/runtime/src/lib.rs",
        ]
    );
}

#[test]
fn declared_modules_follow_file_modules_but_not_hidden_private_or_inline_ones() {
    let tracked = Tracked::new(
        [
            "crates/kxed/src/lib.rs",
            "crates/kxed/src/plugin/mod.rs",
            "crates/kxed/src/logging/mod.rs",
            "crates/kxed/src/limits.rs",
            "crates/kxed/src/internals.rs",
            "crates/kxed/src/hidden.rs",
            "crates/kxed/src/private.rs",
            "crates/kxed/src/app/mod.rs",
            "crates/kxed/src/app/builder.rs",
        ]
        .map(str::to_owned),
    );
    let lib = "mod private;\npub mod plugin;\npub mod logging;\n#[doc(hidden)]\npub mod hidden;\npub mod __internals;\npub mod limits;\npub mod http {\n    pub mod inline;\n}\npub mod missing;\n";
    assert_eq!(
        declared_files("crates/kxed/src/lib.rs", lib, &tracked),
        [
            "crates/kxed/src/plugin/mod.rs",
            "crates/kxed/src/logging/mod.rs",
            "crates/kxed/src/limits.rs"
        ]
    );
    assert_eq!(
        declared_files("crates/kxed/src/app/mod.rs", "pub mod builder;\n", &tracked),
        ["crates/kxed/src/app/builder.rs"]
    );
}

#[test]
fn a_type_exported_from_a_declared_module_file_needs_a_glossary_entry() {
    let glossary = "| 术语 | 定义 |\n| --- | --- |\n| Plugin | 插件 |\n";
    let sources = [(
        "crates/core/src/plugin/mod.rs".to_owned(),
        "mod api;\npub use api::{Plugin, PluginId};\n".to_owned(),
    )];
    assert_eq!(
        check(glossary, &sources),
        [
            "crates/core/src/plugin/mod.rs:2: exports `PluginId`, which docs/reference/GLOSSARY.md does not mention; add a glossary entry for it"
        ]
    );
}
