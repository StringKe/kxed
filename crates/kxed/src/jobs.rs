use crate::mailbox::{initialize_dispatch_registry, DispatchReg};
use crate::Result;
use std::collections::HashMap;

pub(crate) fn check_kind_collision() -> Result<()> {
    kxed_task::validate_registry().map_err(|error| error.to_string())?;
    kxed_resident::validate_residents().map_err(|error| error.to_string())?;
    let mut seen = HashMap::new();
    for declaration in inventory::iter::<kxed_task::TaskDeclaration> {
        insert_kind(&mut seen, declaration.kind, declaration.identity)?;
    }
    for registration in inventory::iter::<DispatchReg> {
        insert_kind(&mut seen, registration.kind, registration.name)?;
    }
    for declaration in inventory::iter::<kxed_resident::ResidentDecl> {
        insert_kind(&mut seen, declaration.kind, declaration.namespace)?;
    }
    initialize_dispatch_registry();
    Ok(())
}

fn insert_kind(seen: &mut HashMap<u16, &'static str>, kind: u16, name: &'static str) -> Result<()> {
    if kind <= kxed_fabric::KIND_RESERVED {
        return Err(format!(
            "kind {kind} for full identity {name} is reserved by kxed; use a non-reserved explicit kind"
        )
        .into());
    }
    if let Some(previous) = seen.get(&kind) {
        return Err(format!(
            "kind {kind} collision between full identities {previous} and {name}; assign a distinct non-reserved kind"
        )
        .into());
    }
    seen.insert(kind, name);
    Ok(())
}
