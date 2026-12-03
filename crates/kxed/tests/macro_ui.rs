// 能编译并运行的宏用例作为本二进制的模块由主构建编译；trybuild 只剩 compile_fail，走 cargo check。
// 不并进 integration：那里启动真实 App，这些用例的注册会进入每个 App 的 inventory。
#[test]
fn macro_contract_diagnostics() {
    trybuild::TestCases::new().compile_fail("tests/ui/fail/*.rs");
}

// rustc 的实现清单与路径缩写随选入的 crate 变化，这里的快照取自 gate 的 `--all-features`；
// 实现清单的前几项来自 auth、authz、batch-ingest、cache、i18n-db，`Future` 与 `Result` 路径在全特性下写全路径。
#[cfg(all(
    feature = "auth",
    feature = "authz",
    feature = "batch-ingest",
    feature = "cache",
    feature = "i18n-db",
    feature = "mail",
    feature = "rollups",
    feature = "seaorm-sqlite",
    feature = "spreadsheet-xlsx"
))]
#[test]
fn macro_contract_diagnostics_all_features() {
    trybuild::TestCases::new().compile_fail("tests/ui/fail_all_features/*.rs");
}

#[path = "ui/pass/command_derive.rs"]
#[allow(dead_code)]
mod command_derive;

#[path = "ui/pass/config_section_derive.rs"]
#[allow(dead_code)]
mod config_section_derive;

#[path = "ui/pass/dispatch_attributes.rs"]
#[allow(clippy::let_underscore_future)]
mod dispatch_attributes;

#[path = "ui/pass/dispatch_caller_context.rs"]
#[allow(clippy::let_underscore_future)]
mod dispatch_caller_context;

#[path = "ui/pass/dispatch_hygiene.rs"]
#[allow(clippy::let_underscore_future)]
mod dispatch_hygiene;

#[path = "ui/pass/facade_surface.rs"]
#[allow(dead_code, clippy::unused_unit, clippy::let_underscore_future)]
mod facade_surface;

#[path = "ui/pass/module_paths.rs"]
#[allow(dead_code, clippy::let_underscore_future)]
mod module_paths;

#[path = "ui/pass/name_collisions.rs"]
#[allow(dead_code)]
mod name_collisions;

#[path = "ui/pass/on_once.rs"]
mod on_once;

#[path = "ui/pass/raw_identifiers.rs"]
#[allow(dead_code, clippy::let_underscore_future)]
mod raw_identifiers;

#[path = "ui/pass/resident_default_name.rs"]
mod resident_default_name;

#[path = "ui/pass/task_strategy.rs"]
mod task_strategy;

#[path = "ui/pass/username_or_id_command.rs"]
#[allow(dead_code)]
mod username_or_id_command;
