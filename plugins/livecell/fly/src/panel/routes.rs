use super::Panel;
use kxed_livecell_sdui::MountError;
use std::collections::BTreeSet;

pub(super) fn join(base: &str, path: &str) -> String {
    crate::ResourceRoutes::new(format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    ))
    .index()
}

impl Panel {
    pub(super) fn validate(&self) -> Result<(), MountError> {
        if self.invalid_relation
            || self.shared.id.is_empty()
            || self
                .shared
                .id
                .chars()
                .any(|c| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        {
            return Err(MountError::InvalidPath);
        }
        if let Some(name) = &self.shared.tenant_parameter {
            if name.is_empty()
                || !self
                    .base
                    .split('/')
                    .any(|segment| segment == format!("{{{name}}}"))
            {
                return Err(MountError::InvalidPath);
            }
        }
        let mut paths = BTreeSet::new();
        for entry in &self.shared.entries {
            if !paths.insert(&entry.path) {
                return Err(MountError::DuplicatePath(entry.path.clone()));
            }
        }
        Ok(())
    }
}
