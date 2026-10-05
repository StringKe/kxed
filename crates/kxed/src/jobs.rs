use crate::mailbox::{initialize_dispatch_registry, DispatchReg};
use crate::Result;
use std::collections::HashMap;

/// Task、Resident 与 dispatch 各有自己的 64 位键空间：前两者由各自的注册表校验，
/// 这里校验 dispatch，碰撞诊断给出两处声明的位置。
pub(crate) fn check_kind_collision() -> Result<()> {
    kxed_task::validate_registry().map_err(|error| error.to_string())?;
    kxed_resident::validate_residents().map_err(|error| error.to_string())?;
    check_dispatches(
        inventory::iter::<DispatchReg>
            .into_iter()
            .map(|registration| (registration.key, registration.name, registration.source)),
    )?;
    initialize_dispatch_registry();
    Ok(())
}

fn check_dispatches(
    declarations: impl Iterator<Item = (u64, &'static str, &'static str)>,
) -> Result<()> {
    let mut seen: HashMap<u64, (&'static str, &'static str)> = HashMap::new();
    for (key, identity, source) in declarations {
        if let Some((previous_identity, previous_source)) = seen.insert(key, (identity, source)) {
            if previous_identity == identity {
                return Err(format!(
                    "dispatch identity {identity} is declared twice: {previous_source} and {source}; give one an explicit identity"
                )
                .into());
            }
            return Err(format!(
                "dispatch key {key} collision between {previous_identity} ({previous_source}) and {identity} ({source}); give one #[dispatch] an explicit identity"
            )
            .into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_identity_from_two_places_names_both_sources() {
        let error = check_dispatches(
            [
                (40_000, "app::quote", "app::pricing::quote"),
                (40_000, "app::quote", "app::legacy::quote"),
            ]
            .into_iter(),
        )
        .expect_err("duplicate identity");
        assert_eq!(
            error.to_string(),
            "dispatch identity app::quote is declared twice: app::pricing::quote and app::legacy::quote; give one an explicit identity"
        );
    }

    #[test]
    fn a_key_collision_between_identities_names_both_sources() {
        let error = check_dispatches(
            [
                (40_001, "app::a", "app::one::a"),
                (40_001, "app::b", "app::two::b"),
            ]
            .into_iter(),
        )
        .expect_err("key collision");
        let message = error.to_string();
        assert!(
            message.contains("app::a (app::one::a)") && message.contains("app::b (app::two::b)"),
            "{message}"
        );
    }
}
