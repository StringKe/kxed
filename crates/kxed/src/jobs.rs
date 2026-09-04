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

pub(crate) fn check_kind_collision() -> Result<()> {
    kxed_task::validate_registry().map_err(|error| error.to_string())?;
    kxed_resident::validate_residents().map_err(|error| error.to_string())?;
    let mut seen = HashMap::new();
    for declaration in inventory::iter::<kxed_task::TaskDeclaration> {
        insert_kind(
            &mut seen,
            declaration.kind,
            declaration.identity,
            Declaration::Task,
        )?;
    }
    for registration in inventory::iter::<DispatchReg> {
        insert_kind(
            &mut seen,
            registration.kind,
            registration.name,
            Declaration::Dispatch,
        )?;
    }
    for declaration in inventory::iter::<kxed_resident::ResidentDecl> {
        insert_kind(
            &mut seen,
            declaration.kind,
            declaration.namespace,
            Declaration::Resident,
        )?;
    }
    initialize_dispatch_registry();
    Ok(())
}

fn insert_kind(
    seen: &mut HashMap<u16, (&'static str, Declaration)>,
    kind: u16,
    name: &'static str,
    declaration: Declaration,
) -> Result<()> {
    if kind <= kxed_fabric::KIND_RESERVED {
        return Err(format!(
            "kind {kind} for full identity {name} is reserved by kxed; {}",
            declaration.remedy()
        )
        .into());
    }
    if let Some((previous, previous_declaration)) = seen.get(&kind) {
        return Err(format!(
            "kind {kind} collision between full identities {previous} and {name}; {}, or {}",
            declaration.remedy(),
            previous_declaration.remedy()
        )
        .into());
    }
    seen.insert(kind, (name, declaration));
    Ok(())
}
