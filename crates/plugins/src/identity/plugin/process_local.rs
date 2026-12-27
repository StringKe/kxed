use kxed_core::plugin::{PluginResult, ProcessLocalProbe};

pub(crate) fn process_local_reason(
    backend: &super::IdentityBackend,
    probe: &ProcessLocalProbe,
) -> PluginResult<Option<String>> {
    let indeterminate = |reason: &str| {
        format!(
            "identity is unable to verify whether its SQLite database is a process-local in-memory database ({reason}); switch to a shared database or set fabric.allow_process_local = [\"identity\"]"
        )
    };
    let check = match backend {
        super::IdentityBackend::Memory => {
            return Ok(Some(
                "identity uses MemoryIdentityStore which is process-local".into(),
            ));
        }
        super::IdentityBackend::Custom(s) => (
            s.check_process_local(),
            "identity uses a process-local store (in-memory store or in-memory SQLite) injected via IdentityPlugin::with_store(...)",
        ),
        super::IdentityBackend::Sql => {
            #[cfg(feature = "seaorm")]
            if probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
                (
                    crate::seaorm::check_database_process_local(probe)?,
                    "identity sql backend uses SeaOrmPlugin backed by an in-memory SQLite database, which is process-local",
                )
            } else {
                return Ok(None);
            }
            #[cfg(not(feature = "seaorm"))]
            {
                let _ = probe;
                return Ok(None);
            }
        }
    };
    Ok(match check.0 {
        Ok(false) => None,
        Ok(true) => Some(check.1.into()),
        Err(reason) => Some(indeterminate(&reason)),
    })
}
