//! 退场与重命名登记表：每条记录包含禁用名、现行写法与批次标签，由 `removed_names` 与 `code_identifiers` 共用。
//! 不带批次标签的内部重命名表见 `internal.rs`。

mod auth;
mod codes;
mod config_keys;
mod framework;
mod internal;
mod livecell;
mod metrics;
mod observability;
mod plugins;
mod predicates;
mod removed;
mod task;
mod variables;

pub(super) use internal::INTERNAL;
pub(super) use removed::REMOVED;

/// （已删除的名字, 现行写法, 改名批次标签）。
pub(super) fn renames() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)>
{
    framework::RENAMES
        .iter()
        .chain(task::RENAMES)
        .chain(plugins::RENAMES)
        .chain(auth::RENAMES)
        .chain(variables::RENAMES)
        .chain(metrics::RENAMES)
        .chain(codes::RENAMES)
        .chain(config_keys::RENAMES)
        .chain(observability::RENAMES)
        .chain(predicates::RENAMES)
        .chain(livecell::RENAMES)
}
