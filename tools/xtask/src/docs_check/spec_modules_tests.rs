use super::spec_modules::{check, exports};
use std::collections::BTreeSet;

const LIB: &str = r#"#![doc = include_str!("../README.md")]
pub mod app;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
pub use api::{AppErr, Result};
/// 文档注释里的 `{` 不改变模块层级。
pub mod identity {
    pub use kxed_core::{
        Identity, TaskIdentity,
    };
    #[cfg_attr(
        docsrs,
        doc(cfg(feature = "x"))
    )]
    pub mod nested {
        pub use x::{Inner as Renamed, Anonymous as _};
    }
}
pub mod tokio {
    pub use ::tokio::*;
    #[doc(hidden)]
    pub use ::tokio::{main as __main};
}
#[doc(hidden)]
pub mod __private {
    pub use crate::Hidden;
}
mod contract_examples {}
"#;

const TABLES: &str = "### 公开名字与 prelude\n\n| 类别 | 名字 |\n|---|---|\n| 类型 | `AppErr`、`Result` |\n\n| 模块 | 内容 |\n|---|---|\n| `kxed::app` | 运行句柄 |\n| `kxed::identity` | `Identity`、`TaskIdentity`，子模块 `nested`（`Renamed`） |\n| 其他 | `tokio` |\n";

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn exports_follow_public_inline_modules_and_skip_hidden_items() {
    let found = exports(LIB);
    assert_eq!(
        found.root,
        set(&["app", "AppErr", "Result", "identity", "tokio"])
    );
    assert_eq!(
        found.modules.get("identity"),
        Some(&set(&["Identity", "TaskIdentity", "nested", "Renamed"]))
    );
    assert_eq!(found.modules.get("tokio"), Some(&BTreeSet::new()));
    assert!(!found.modules.contains_key("__private"), "{found:?}");
    assert!(!found.modules.contains_key("app"), "{found:?}");
}

#[test]
fn tables_listing_every_export_pass() {
    assert_eq!(check(TABLES, LIB), Vec::<String>::new());
}

#[test]
fn a_module_name_missing_from_its_row_fails() {
    let spec = TABLES.replace("、`TaskIdentity`", "");
    let failures = check(&spec, LIB);
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(
        failures[0].contains("`kxed::identity::TaskIdentity`"),
        "{failures:#?}"
    );
}

#[test]
fn a_module_without_a_row_and_a_stale_row_both_fail() {
    let spec = TABLES.replace("`kxed::identity`", "`kxed::gone`");
    let failures = check(&spec, LIB);
    assert_eq!(failures.len(), 2, "{failures:#?}");
    assert!(
        failures[0].contains("has no `kxed::identity` row"),
        "{failures:#?}"
    );
    assert!(failures[1].contains("`kxed::gone` row"), "{failures:#?}");
}

#[test]
fn a_root_name_listed_nowhere_fails() {
    let spec = TABLES.replace("、`Result`", "");
    let failures = check(&spec, LIB);
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(failures[0].contains("`kxed::Result`"), "{failures:#?}");
}

#[test]
fn a_spec_without_the_tables_fails() {
    let failures = check("### 公开名字与 prelude\n\n正文\n", LIB);
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(
        failures[0].contains("needs the root-path table"),
        "{failures:#?}"
    );
}
