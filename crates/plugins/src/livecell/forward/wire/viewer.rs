use super::{LcHeader, LcOp, LC_VERSION};
use kxed_livecell::Viewer;

impl LcHeader {
    pub(crate) fn from_viewer(epoch: [u8; 8], op: LcOp, viewer: &Viewer) -> Self {
        Self {
            version: LC_VERSION,
            epoch,
            op,
            channel: 0,
            guard: viewer.guard().map(str::to_string),
            subject: viewer.subject().map(str::to_string),
            tenant: viewer.tenant().map(str::to_string),
            auth_session: viewer.auth_session().map(str::to_string),
            sso_session_binding: viewer.sso_session_binding(),
            impersonator: viewer.impersonator().map(str::to_string),
            principal_type: viewer.principal().and_then(|uid| {
                let default_type = viewer.guard().unwrap_or("User");
                (uid.entity_type() != default_type).then(|| uid.entity_type().to_owned())
            }),
        }
    }

    pub(crate) fn viewer(&self) -> Viewer {
        let mut viewer = match &self.subject {
            Some(subject) => {
                let mut viewer = Viewer::authenticated(subject.clone());
                if let Some(session) = &self.auth_session {
                    viewer = viewer.with_auth_session(session.clone());
                } else if let Some(binding) = self.sso_session_binding {
                    viewer = viewer.with_sso_session_binding(binding);
                }
                if let Some(operator) = &self.impersonator {
                    viewer = viewer.with_impersonator(operator.clone());
                }
                match &self.tenant {
                    Some(tenant) => viewer.with_tenant(tenant.clone()),
                    None => viewer,
                }
            }
            None => Viewer::anonymous(),
        };
        if let Some(guard) = &self.guard {
            viewer = viewer.with_guard(guard.clone());
        }
        if let (Some(entity_type), Some(subject)) = (&self.principal_type, &self.subject) {
            if let Ok(uid) =
                kxed_core::auth::PrincipalUid::new(entity_type.as_str(), subject.as_str())
            {
                viewer = viewer.with_principal(uid);
            }
        }
        viewer
    }
}

impl std::fmt::Debug for LcHeader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LcHeader")
            .field("version", &self.version)
            .field("epoch", &self.epoch)
            .field("op", &self.op)
            .field("channel", &self.channel)
            .field("guard", &self.guard)
            .field("subject", &self.subject)
            .field("tenant", &self.tenant)
            .field(
                "auth_session",
                &self.auth_session.as_ref().map(|_| "[REDACTED]"),
            )
            .field("impersonator", &self.impersonator)
            .field("principal_type", &self.principal_type)
            .finish()
    }
}
