use super::prelude::{check, exports};

const PRELUDE: &str = "pub use crate::config::{ConfigLoader, ConfigSection};
#[cfg(any(
    feature = \"a\",
    feature = \"b\"
))]
pub use crate::plugins::cache::AppCtxCache as _;
/// 扩展 trait。
pub use crate::{
    app::AppCtxAccess as _,
    CallFailure as _,
};
pub use ::tokio;
pub use kxed_macros::{task, CallFailure, Serialize};
pub use serde::ser::Serialize;
";

fn spec(macros: &str, traits: &str, types: &str) -> String {
    format!(
        "# SPEC\n\nprelude 只放常用的名字：\n\n| 类别 | 名字 |\n|---|---|\n| 宏 | {macros} |\n| 类型 | {types} |\n| 匿名引入的 trait | {traits} |\n| 其他 | `tokio` |\n\n后文 `Unlisted`。\n"
    )
}

const MACROS: &str = "`task`，`Serialize`、`CallFailure` 与 `ConfigSection` derive";
const TRAITS: &str = "`AppCtxAccess`（`ctx.state()`）、`CallFailure`，打开 `a`、`b` feature 时另有 `AppCtxCache`（`ctx.cache()`）";
const TYPES: &str = "`ConfigLoader`、`ConfigSection`";

#[test]
fn exports_group_by_table_row() {
    let found = exports(PRELUDE);
    let set = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    assert_eq!(found.macros, set(&["CallFailure", "Serialize", "task"]));
    assert_eq!(found.traits, set(&["AppCtxAccess", "CallFailure"]));
    assert_eq!(found.gated_traits, set(&["AppCtxCache"]));
    assert_eq!(
        found.named,
        set(&["ConfigLoader", "ConfigSection", "Serialize", "tokio"])
    );
}

#[test]
fn matching_table_passes() {
    assert_eq!(
        check(&spec(MACROS, TRAITS, TYPES), PRELUDE),
        Vec::<String>::new()
    );
}

#[test]
fn missing_and_stale_names_both_fail() {
    let failures = check(&spec(MACROS, TRAITS, "`ConfigSection`、`Removed`"), PRELUDE);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("exports `ConfigLoader`"),
        "{failures:?}"
    );
    assert!(failures[1].contains("lists `Removed`"), "{failures:?}");
}

#[test]
fn gated_trait_listed_without_feature_fails() {
    let traits = "`AppCtxAccess`、`CallFailure`、`AppCtxCache`";
    let failures = check(&spec(MACROS, traits, TYPES), PRELUDE);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures.iter().any(|failure| failure
            .contains("`匿名引入的 trait` row of the prelude table lists `AppCtxCache`")),
        "{failures:?}"
    );
    assert!(
        failures.iter().any(|failure| failure
            .contains("exports `AppCtxCache` but the `匿名引入的 trait（feature）` row")),
        "{failures:?}"
    );
}

#[test]
fn missing_macro_fails() {
    let failures = check(&spec("`Serialize`、`CallFailure`", TRAITS, TYPES), PRELUDE);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("exports `task` but the `宏` row"),
        "{failures:?}"
    );
}
