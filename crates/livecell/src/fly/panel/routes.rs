use super::{Deadlines, Panel, not_found, page, resource};
use crate::sdui::{LivecellRuntime, MountError};
use std::collections::BTreeSet;
use std::sync::Arc;

pub(super) fn join(base: &str, path: &str) -> String {
    crate::fly::ResourceRoutes::new(format!(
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
        for pending in &self.frontend {
            if let Some(problem) = &pending.invalid {
                return Err(MountError::ProcedureMismatch(format!(
                    "frontend page {}: {problem}",
                    pending.pattern
                )));
            }
            pending.csp.validate().map_err(|problem| {
                MountError::ProcedureMismatch(format!(
                    "frontend page {}: {problem}",
                    pending.pattern
                ))
            })?;
        }
        Ok(())
    }

    /// 注册失败必须终止宿主启动，不能继续使用部分注册的路由。
    pub fn register(mut self, runtime: &LivecellRuntime) -> Result<(), MountError> {
        self.prepare_api_tokens()?;
        self.validate()?;
        if let Some(entry) = not_found::entry(&self.base, &self.shared.entries) {
            self.shared.entries.push(entry);
        }
        self.procedures.register(&self.shared.id, runtime)?;
        self.shared.deadlines =
            Deadlines::within(runtime.config().command_timeout, self.navigation_timeout);
        let pending_frontend = std::mem::take(&mut self.frontend);
        let shared = Arc::new(self.shared);
        for entry in &shared.entries {
            let factory = entry.factory.clone();
            let crumb = entry.crumb.clone();
            let cluster = entry.cluster;
            let has_inner_page = entry.has_inner_page;
            let clear_on_forbidden_event = entry.clear_on_forbidden_event;
            let shared = shared.clone();
            let catch_all = not_found::is_entry(&entry.path);
            runtime.page(entry.path.clone(), move || {
                page::PanelPage::new(
                    shared.clone(),
                    factory.clone(),
                    crumb.clone(),
                    cluster,
                    catch_all,
                    has_inner_page,
                    clear_on_forbidden_event,
                )
            })?;
        }
        resource::offer_transfers(&shared, self.transfers, runtime);
        super::frontend::offer_routes(&shared, pending_frontend);
        super::frame::offer_shell(&shared, runtime);
        Ok(())
    }
}
