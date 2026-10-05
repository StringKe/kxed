use crate::mailbox::{initialize_dispatch_registry, DispatchReg};
use crate::Result;
use std::collections::HashMap;

/// 三类声明共用同一张 u16 kind 表，碰撞诊断必须给出对该声明可执行的补救。
#[derive(Clone, Copy)]
enum Declaration {
    Task,
    Dispatch,
    Resident,
}

impl Declaration {
    fn remedy(self) -> &'static str {
        match self {
            Self::Task => "give the #[task] an explicit non-reserved kind",
            Self::Resident => "give the #[resident] an explicit non-reserved kind",
            Self::Dispatch => "give the #[dispatch] an explicit non-reserved kind",
        }
    }
}

/// 一条声明的 identity 与它在源码中的位置；同 identity 的两条声明只有位置能区分。
#[derive(Clone, Copy)]
struct Declared {
    identity: &'static str,
    source: &'static str,
    declaration: Declaration,
}

pub(crate) fn check_kind_collision() -> Result<()> {
    kxed_task::validate_registry().map_err(|error| error.to_string())?;
    kxed_resident::validate_residents().map_err(|error| error.to_string())?;
    let tasks = inventory::iter::<kxed_task::TaskDeclaration>
        .into_iter()
        .map(|declaration| {
            (
                declaration.kind,
                Declared {
                    identity: declaration.identity,
                    source: declaration.source,
                    declaration: Declaration::Task,
                },
            )
        });
    let dispatches = inventory::iter::<DispatchReg>
        .into_iter()
        .map(|registration| {
            (
                registration.kind,
                Declared {
                    identity: registration.name,
                    source: registration.source,
                    declaration: Declaration::Dispatch,
                },
            )
        });
    let residents = inventory::iter::<kxed_resident::ResidentDecl>
        .into_iter()
        .map(|declaration| {
            (
                declaration.kind,
                Declared {
                    identity: declaration.namespace,
                    source: declaration.type_path,
                    declaration: Declaration::Resident,
                },
            )
        });
    check_declarations(tasks.chain(dispatches).chain(residents))?;
    initialize_dispatch_registry();
    Ok(())
}

fn check_declarations(declarations: impl Iterator<Item = (u16, Declared)>) -> Result<()> {
    let mut seen = HashMap::new();
    for (kind, declared) in declarations {
        insert_kind(&mut seen, kind, declared)?;
    }
    Ok(())
}

fn insert_kind(seen: &mut HashMap<u16, Declared>, kind: u16, declared: Declared) -> Result<()> {
    let Declared {
        identity,
        source,
        declaration,
    } = declared;
    if kind <= kxed_fabric::KIND_RESERVED {
        return Err(format!(
            "kind {kind} for full identity {identity} ({source}) is reserved by kxed; {}",
            declaration.remedy()
        )
        .into());
    }
    if let Some(previous) = seen.get(&kind) {
        if previous.identity == identity {
            return Err(format!(
                "identity {identity} is declared twice: {} and {source}; give one an explicit identity",
                previous.source
            )
            .into());
        }
        return Err(format!(
            "kind {kind} collision between full identities {} ({}) and {identity} ({source}); {}, or {}",
            previous.identity,
            previous.source,
            declaration.remedy(),
            previous.declaration.remedy()
        )
        .into());
    }
    seen.insert(kind, declared);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(identity: &'static str, source: &'static str) -> Declared {
        Declared {
            identity,
            source,
            declaration: Declaration::Dispatch,
        }
    }

    #[test]
    fn the_same_identity_from_two_places_names_both_sources() {
        let error = check_declarations(
            [
                (40_000, declared("app::quote", "app::pricing::quote")),
                (40_000, declared("app::quote", "app::legacy::quote")),
            ]
            .into_iter(),
        )
        .expect_err("duplicate identity");
        assert_eq!(
            error.to_string(),
            "identity app::quote is declared twice: app::pricing::quote and app::legacy::quote; give one an explicit identity"
        );
    }

    #[test]
    fn a_kind_collision_between_identities_names_both_sources() {
        let error = check_declarations(
            [
                (40_001, declared("app::a", "app::one::a")),
                (40_001, declared("app::b", "app::two::b")),
            ]
            .into_iter(),
        )
        .expect_err("kind collision");
        let message = error.to_string();
        assert!(
            message.contains("app::a (app::one::a)") && message.contains("app::b (app::two::b)"),
            "{message}"
        );
    }
}
