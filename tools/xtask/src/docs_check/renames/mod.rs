//! 已删除与改名的名字。一轮改名同时给出旧名、现行写法与现行 UPGRADING 小节，三者记在同一行，
//! 由 `removed_names` 与 `upgrading_links` 并入各自的名单，免得两张表各登记一半；匹配规则与 `REMOVED` 相同。
//! 没有 UPGRADING 小节的内部改名只记旧名与现行写法，见 `internal.rs`。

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
mod sections;
mod task;
mod variables;

pub(super) use internal::INTERNAL;
pub(super) use removed::REMOVED;
pub(super) use sections::CURRENT_SECTIONS;

/// （已删除的名字, 现行写法, 现行小节）。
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
